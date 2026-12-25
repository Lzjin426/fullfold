//! Quiet export controller.

use super::*;

impl AppView {
    pub fn open_quiet_export_dialog(
        &mut self,
        ids: Vec<ItemId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_export_dialog(ids, ExportTarget::Quiet, window, cx);
    }

    /// 直达 Obsidian 目标预设的同一套导出弹窗。
    pub fn open_obsidian_export_dialog(
        &mut self,
        ids: Vec<ItemId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_export_dialog(ids, ExportTarget::Obsidian, window, cx);
    }

    pub fn open_export_dialog(
        &mut self,
        ids: Vec<ItemId>,
        target: ExportTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ids.is_empty() {
            return;
        }
        self.dismiss_transient_overlays();
        // 菜单项点击后焦点随菜单移除；先还根层，保证 Esc / Enter / Tab 立即走弹窗路由。
        self.grid_focus.focus(window, cx);
        // 导出前先把阅读器里未按回车的批注草稿落盘，后续读库才会带上它。
        self.flush_highlight_note(cx);
        let default_title = if ids.len() == 1 {
            self.clip_reader
                .as_ref()
                .filter(|c| c.id == ids[0])
                .and_then(|c| c.item.as_ref())
                .map(|i| i.title.clone())
                .or_else(|| {
                    self.collection.items
                        .iter()
                        .find(|i| i.id == ids[0])
                        .map(|i| i.title.clone())
                })
                .unwrap_or_else(|| crate::i18n::t("未命名剪藏").to_string())
        } else {
            crate::i18n::tf("批量导出 {} 条", &[("0", format!("{}", ids.len()))])
        };
        let title_input = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder(crate::i18n::t("填写文档标题"));
            st.set_value(default_title.clone(), window, cx);
            st
        });
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("搜索文件夹")));
        let obsidian_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(crate::i18n::t("搜索文件夹"))
        });
        let title_sub = cx.subscribe_in(&title_input, window, |this, _ent, ev: &InputEvent, _, cx| {
            let focused = match ev {
                InputEvent::Focus => true,
                InputEvent::Blur => false,
                _ => return,
            };
            if let Some(q) = &mut this.quiet_integration.quiet_dialog {
                q.title_focused = focused;
            }
            cx.notify();
        });
        let search_sub = cx.subscribe_in(&search_input, window, |this, ent, ev: &InputEvent, _, cx| {
            let Some(q) = &mut this.quiet_integration.quiet_dialog else {
                return;
            };
            match ev {
                InputEvent::Change => {
                    // 导出途中不接受筛选词变更，避免视觉上与已提交任务不一致。
                    if !q.exporting {
                        q.search_text = ent.read(cx).value().to_string();
                    }
                }
                InputEvent::Focus => q.search_focused = true,
                InputEvent::Blur => q.search_focused = false,
                _ => return,
            }
            cx.notify();
        });
        let obsidian_sub = cx.subscribe_in(
            &obsidian_search_input,
            window,
            |this, ent, ev: &InputEvent, _, cx| {
                let Some(q) = &mut this.quiet_integration.quiet_dialog else {
                    return;
                };
                match ev {
                    InputEvent::Change => {
                        if !q.exporting {
                            q.obsidian.search_text = ent.read(cx).value().to_string();
                        }
                    }
                    InputEvent::Focus => q.obsidian.search_focused = true,
                    InputEvent::Blur => q.obsidian.search_focused = false,
                    _ => return,
                }
                cx.notify();
            },
        );

        let mut obsidian = ObsidianExportState::new(obsidian_search_input);
        obsidian.selected_vault_root = self.settings.obsidian_vault.clone().unwrap_or_default();
        obsidian.selected_folder = self.settings.obsidian_folder.clone().unwrap_or_default();
        obsidian.loading_vaults = target == ExportTarget::Obsidian;
        // 打开弹窗时滑块直接落在当前目标，不播残留动画；切换目标才平滑平移。
        self.presentation
            .export_target_slide
            .jump(target.index() as f32);
        self.quiet_integration.quiet_dialog = Some(QuietExportDialog {
            ids: ids.clone(),
            target,
            obsidian,
            folder_dir: self.quiet_integration.last_export_folder.clone(),
            target_titles: [default_title.clone(), default_title.clone(), default_title],
            target_ribbon_open: false,
            target_ribbon_locked: false,
            target_ribbon_x: {
                let (_, xs) = export_ribbon_layout(false);
                [
                    crate::motion::Tween::new(xs[0]),
                    crate::motion::Tween::new(xs[1]),
                    crate::motion::Tween::new(xs[2]),
                ]
            },
            target_ribbon_w: crate::motion::Tween::new(export_ribbon_layout(false).0),
            target_ribbon_leave_seq: 0,
            title_input,
            search_input,
            search_text: String::new(),
            title_focused: false,
            search_focused: false,
            _subs: vec![title_sub, search_sub, obsidian_sub],
            cli_bin: crate::quiet_cli::find_quiet_bin(),
            loading_libs: target == ExportTarget::Quiet,
            loading_folders: false,
            exporting: false,
            creating_folder: false,
            error: None,
            libraries: Vec::new(),
            selected_lib: String::new(),
            selected_lib_path: self.settings.quiet_library.clone().unwrap_or_default(),
            folders: Vec::new(),
            selected_folder: self.settings.quiet_folder.clone().unwrap_or_default(),
            folder_toggled: HashSet::new(),
            include_highlights: self.settings.quiet_include_highlights,
            open_after: true,
            lib_menu_open: false,
            folder_picker_open: false,
            new_folder_input: None,
            linked: None,
            lost: false,
            relink: false,
            link_existing: false,
            link_input: None,
            link_query: String::new(),
            link_loading: false,
            link_results: Vec::new(),
            link_error: None,
            link_ambiguous: None,
            export_done: 0,
            export_total: 0,
            export_current: String::new(),
        });
        // 单篇「已关联」文章：直接进状态卡，不需要库列表；失联状态显示「重新关联」。
        // 双向同步关闭时不走状态卡：历史关联指针不拦截单向导出，后续按新建文档导出。
        if target == ExportTarget::Quiet && ids.len() == 1 && QUIET_TWO_WAY_SYNC_ENABLED {
            let item = self
                .clip_reader
                .as_ref()
                .filter(|clip| clip.item.as_ref().is_some_and(|i| i.id == ids[0]))
                .and_then(|clip| clip.item.as_ref())
                .or_else(|| self.collection.sel_item.as_ref().filter(|(id, _, _)| *id == ids[0]).map(|(_, item, _)| item))
                .or_else(|| self.collection.sel_items.iter().find(|item| item.id == ids[0]));
            if let Some(item) = item {
                if let Some(doc) = item.quiet_doc.clone() {
                    if let Some(q) = &mut self.quiet_integration.quiet_dialog {
                        q.linked = Some(doc);
                        q.lost = self.quiet_integration.quiet_lost.contains(&ids[0]);
                        q.loading_libs = false;
                    }
                    cx.notify();
                    return;
                }
            }
        }
        match target {
            ExportTarget::Quiet => self.bg.send(Job::QuietLoadLibraries),
            ExportTarget::Obsidian => self.bg.send(Job::ObsidianLoadVaults),
            ExportTarget::Folder => {}
        }
        cx.notify();
    }

    /// 在 Quiet 中打开已关联文档。
    pub fn open_linked_quiet_doc(&mut self, cx: &mut Context<Self>) {
        let Some(q) = &self.quiet_integration.quiet_dialog else {
            return;
        };
        let (Some(bin), Some(doc)) = (q.cli_bin.clone(), q.linked.clone()) else {
            return;
        };
        let (library, path) = crate::bg::quiet_doc_cli_args(&doc);
        self.bg.send(Job::QuietOpenDoc {
            bin,
            library,
            doc: path,
            fallback_path: None,
        });
        cx.notify();
    }

    /// 解除关联：保留 Quiet 文档与已存版本，只清掉条目上的指针。
    pub fn unlink_quiet_doc(&mut self, cx: &mut Context<Self>) {
        let Some(q) = &self.quiet_integration.quiet_dialog else {
            return;
        };
        let Some(id) = q.ids.first().cloned() else {
            return;
        };
        self.bg.send(Job::QuietUnlink { id });
        self.quiet_integration.quiet_dialog = None;
        cx.notify();
    }

    /// 关闭弹窗：导出进行中被拦截（X / 遮罩 / Esc 共用）。
    pub fn close_quiet_export_dialog(&mut self) {
        let exporting = self
            .quiet_integration.quiet_dialog
            .as_ref()
            .map(|q| q.exporting)
            .unwrap_or(false);
        if !can_close(exporting) {
            return;
        }
        self.quiet_integration.quiet_dialog = None;
        #[cfg(feature = "devtools")]
        {
            let rects = &self.devtools_hub.rects;
            for slot in [
                &rects.quiet_dialog,
                &rects.quiet_lib_select,
                &rects.quiet_search,
                &rects.quiet_new_folder,
                &rects.quiet_folder_list,
                &rects.quiet_opt_hl,
                &rects.quiet_opt_open,
                &rects.quiet_submit,
                &rects.quiet_cancel,
                &rects.quiet_xml,
                &rects.quiet_close,
            ] {
                slot.set(None);
            }
        }
    }

    /// 分层键盘处理：`escape` 逐层收起/关闭；`enter` 按 `enter_submits` 提交；无输入框聚焦时
    /// 吞掉 Delete / Backspace / Space / Enter，禁止穿透到背后列表/阅读器。返回 `true` 表示已消费。
    pub fn handle_quiet_dialog_key(
        &mut self,
        key: &str,
        cmd: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((
            exporting,
            new_folder_open,
            lib_menu_open,
            folder_picker_open,
            vault_menu_open,
            input_focused,
        )) = self.quiet_integration.quiet_dialog.as_ref().map(|q| {
            let quiet_new_folder_open = q.new_folder_input.is_some();
            let obsidian_new_folder_open = q.obsidian.new_folder_input.is_some();
            (
                q.exporting,
                quiet_new_folder_open || obsidian_new_folder_open,
                q.lib_menu_open,
                q.folder_picker_open || q.obsidian.folder_picker_open,
                q.obsidian.vault_menu_open,
                dialog_key_input_focused(
                    q.title_focused,
                    q.search_focused,
                    q.obsidian.search_focused,
                    quiet_new_folder_open,
                    obsidian_new_folder_open,
                ),
            )
        })
        else {
            return false;
        };
        match key {
            "escape" => {
                match esc_action_full(
                    exporting,
                    new_folder_open,
                    lib_menu_open,
                    folder_picker_open,
                    vault_menu_open,
                ) {
                    EscAction::Ignore => {}
                    EscAction::CancelNewFolder => {
                        self.cancel_quiet_new_folder();
                        if let Some(q) = &mut self.quiet_integration.quiet_dialog {
                            q.obsidian.new_folder_input = None;
                            q.obsidian.creating_folder = false;
                            q.obsidian.pending_new_folder_name = None;
                        }
                    }
                    EscAction::CloseLibMenu => {
                        if let Some(q) = &mut self.quiet_integration.quiet_dialog {
                            q.lib_menu_open = false;
                            q.folder_picker_open = false;
                            q.search_focused = false;
                            q.obsidian.vault_menu_open = false;
                            q.obsidian.folder_picker_open = false;
                            q.obsidian.search_focused = false;
                        }
                    }
                    EscAction::Close => self.close_quiet_export_dialog(),
                }
                cx.notify();
                true
            }
            "enter" => {
                if enter_submits(cmd, input_focused, exporting, new_folder_open) {
                    self.submit_active_export(window, cx);
                    true
                } else {
                    // 交给输入框自己处理（中文输入法选词、内联新建目录的 Enter）。
                    false
                }
            }
            "left" | "right" if !input_focused && !exporting && !new_folder_open => {
                if let Some(cur) = self.quiet_integration.quiet_dialog.as_ref().map(|q| q.target) {
                    let delta = if key == "left" { -1 } else { 1 };
                    self.switch_export_target(cur.step(delta), window, cx);
                }
                true
            }
            _ => should_swallow_key(key, input_focused),
        }
    }

    /// 所选条目里已关联 Quiet 的篇数（批量导出会自动跳过）。
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn quiet_selection_linked_count(&self) -> usize {
        // 双向同步关闭：不在导出弹窗暴露任何「已关联」信息。
        if !QUIET_TWO_WAY_SYNC_ENABLED {
            return 0;
        }
        let Some(q) = &self.quiet_integration.quiet_dialog else {
            return 0;
        };
        q.ids
            .iter()
            .filter(|id| {
                self.collection
                    .sel_items
                    .iter()
                    .any(|item| &item.id == *id && item.quiet_doc.is_some())
            })
            .count()
    }

    pub(crate) fn quiet_selection_kinds(&self) -> Vec<ItemKind> {
        let Some(q) = &self.quiet_integration.quiet_dialog else {
            return Vec::new();
        };
        q.ids
            .iter()
            .map(|id| {
                self.collection.items
                    .iter()
                    .find(|i| &i.id == id)
                    .map(|i| i.kind)
                    .unwrap_or(ItemKind::Article)
            })
            .collect()
    }

    pub fn handle_quiet_libraries(
        &mut self,
        result: std::result::Result<(PathBuf, Vec<QuietLibrary>), String>,
    ) {
        let Some(q) = &mut self.quiet_integration.quiet_dialog else {
            return;
        };
        q.loading_libs = false;
        match result {
            Ok((bin, libs)) => {
                q.cli_bin = Some(bin.clone());
                q.libraries = libs.clone();
                if q.linked.is_some() {
                    // 失联重连面板顺带拉取仓库列表：不改写状态卡视图。
                    return;
                }
                if libs.is_empty() {
                    q.error = Some(crate::i18n::t("Quiet 当前没有打开任何库，请先在 Quiet 里添加文件夹。").into());
                    return;
                }
                let pref = if !q.selected_lib_path.is_empty() {
                    Some(q.selected_lib_path.as_str())
                } else if !q.selected_lib.is_empty() {
                    Some(q.selected_lib.as_str())
                } else {
                    None
                };
                let Some(chosen) = pick_default_library_entry(&libs, pref) else {
                    q.error = Some(
                        crate::i18n::t("Quiet 的库目录当前都不可用（可能已被移动或删除），请先在 Quiet 里确认库位置。")
                            .into(),
                    );
                    return;
                };
                let chosen_name = chosen.name.clone();
                let chosen_key = library_key(chosen).to_string();
                let cli_library = has_duplicate_library_name(&libs, &chosen_name)
                    .then(|| PathBuf::from(&chosen.path))
                    .filter(|p| !p.as_os_str().is_empty());
                q.selected_lib = chosen_name.clone();
                q.selected_lib_path = chosen_key.clone();
                if !q.selected_folder.starts_with(&format!("{chosen_name}/"))
                    && q.selected_folder != chosen_name
                {
                    q.selected_folder = chosen_name.clone();
                }
                q.error = None;
                q.loading_folders = true;
                self.bg.send(Job::QuietLoadFolders {
                    bin,
                    library: chosen_name,
                    library_key: chosen_key,
                    cli_library,
                });
            }
            Err(e) => {
                // CLI 探测失败：再探一次 PATH，决定是「未安装」引导还是库读取错误。
                q.cli_bin = crate::quiet_cli::find_quiet_bin();
                if q.linked.is_none() {
                    q.error = Some(e);
                }
            }
        }
    }

    pub fn handle_quiet_folders(
        &mut self,
        library_key: String,
        result: std::result::Result<Vec<QuietFolder>, String>,
    ) {
        let Some(q) = &mut self.quiet_integration.quiet_dialog else {
            return;
        };
        if q.selected_lib_path != library_key {
            return;
        }
        q.loading_folders = false;
        match result {
            Ok(folders) => {
                let valid = q.selected_folder == q.selected_lib
                    || folders.iter().any(|f| f.path == q.selected_folder);
                if !valid {
                    q.selected_folder = q.selected_lib.clone();
                }
                q.folders = folders;
            }
            Err(e) => {
                q.error = Some(e);
            }
        }
    }

    pub fn handle_quiet_folder_created(
        &mut self,
        library: String,
        library_key: String,
        cli_library: Option<PathBuf>,
        result: std::result::Result<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut reload: Option<(PathBuf, String, String, Option<PathBuf>)> = None;
        let mut clear_search = false;
        {
            let Some(q) = &mut self.quiet_integration.quiet_dialog else {
                return;
            };
            q.creating_folder = false;
            match result {
                Ok(created_path) => {
                    q.new_folder_input = None;
                    q.error = None;
                    q.selected_folder = created_path;
                    // 新建目录必须立刻可见：清空搜索词后重新拉取目录树。
                    q.search_text.clear();
                    q.folder_toggled.clear();
                    clear_search = true;
                    if let Some(bin) = q.cli_bin.clone() {
                        q.loading_folders = true;
                        reload = Some((bin, library, library_key, cli_library));
                    }
                }
                Err(e) => {
                    // 保留输入框，用户可直接改名重试。
                    q.error = Some(e);
                }
            }
        }
        if let Some((bin, library, library_key, cli_library)) = reload {
            self.bg.send(Job::QuietLoadFolders {
                bin,
                library,
                library_key,
                cli_library,
            });
        }
        if clear_search {
            if let Some(q) = &self.quiet_integration.quiet_dialog {
                let input = q.search_input.clone();
                input.update(cx, |st, cx| st.set_value("", window, cx));
                let fh = input.read(cx).focus_handle(cx);
                fh.focus(window, cx);
            }
        }
        cx.notify();
    }

    pub fn handle_quiet_cli_done(&mut self, result: std::result::Result<String, String>) {
        if let Some(q) = &mut self.quiet_integration.quiet_dialog {
            q.export_done = 0;
            q.export_total = 0;
            q.export_current.clear();
        }
        match result {
            Ok(msg) => {
                let saved = self.quiet_integration.quiet_dialog.as_ref().map(|q| {
                    let saved_lib = if !q.selected_lib_path.is_empty() {
                        q.selected_lib_path.clone()
                    } else {
                        q.selected_lib.clone()
                    };
                    (q.ids.clone(), saved_lib, q.selected_folder.clone())
                });
                if let Some((ids, saved_lib, selected_folder)) = saved {
                    self.settings.quiet_library = Some(saved_lib);
                    self.settings.quiet_folder = Some(selected_folder);
                    // 重新关联成功：清掉本次所有条目的失联与忽略状态，提示条立即恢复。
                    for id in &ids {
                        self.quiet_integration.clear_item_sync_status(id);
                    }
                    self.save_preferences();
                }
                self.quiet_integration.quiet_dialog = None;
                self.show_notice(msg);
            }
            Err(e) => {
                if let Some(q) = &mut self.quiet_integration.quiet_dialog {
                    q.exporting = false;
                    q.error = Some(e);
                } else {
                    // 弹窗已关闭也绝不静默吞错：持久通知卡 + 直达「连接」设置。
                    self.notify_important(
                        "quiet-cli-export",
                        crate::i18n::t("导出到 Quiet 失败"),
                        e,
                        true,
                        Some(crate::ui::notifications::NoticeAction::OpenConnections),
                    );
                }
            }
        }
    }

    pub(crate) fn start_quiet_new_folder_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(crate::i18n::t("输入子文件夹名，回车创建")));
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        let sub = cx.subscribe_in(&input, window, |this, ent, ev: &InputEvent, _, cx| {
            if !matches!(ev, InputEvent::PressEnter { .. }) {
                return;
            }
            if this.window_controls.ime_key_consumed.get() {
                return;
            }
            let name = ent.read(cx).value().trim().to_string();
            if name.is_empty() {
                return;
            }
            let job = this.quiet_integration.quiet_dialog.as_mut().and_then(|q| {
                if q.exporting || q.creating_folder {
                    return None;
                }
                let bin = q.cli_bin.clone()?;
                q.creating_folder = true;
                q.error = None;
                let (_, cli_library, parent_in) = resolve_export_target(
                    &q.libraries,
                    &q.selected_lib_path,
                    &q.selected_lib,
                    &q.selected_folder,
                );
                Some(Job::QuietCreateFolder {
                    bin,
                    library: q.selected_lib.clone(),
                    library_key: q.selected_lib_path.clone(),
                    cli_library,
                    parent_in,
                    name,
                })
            });
            if let Some(j) = job {
                this.bg.send(j);
                cx.notify();
            }
        });
        if let Some(q) = &mut self.quiet_integration.quiet_dialog {
            q.new_folder_input = Some((input, sub));
            q.creating_folder = false;
            q.lib_menu_open = false;
            q.folder_picker_open = true;
            q.error = None;
        }
        cx.notify();
    }
    pub fn cancel_quiet_new_folder(&mut self) {
        if let Some(q) = &mut self.quiet_integration.quiet_dialog {
            q.new_folder_input = None;
            q.creating_folder = false;
        }
    }

    /// 内联「确认」：与 Enter 同一条创建路径，共用 `creating_folder` 并发锁。
    pub fn submit_quiet_new_folder(&mut self, cx: &mut Context<Self>) {
        let name = self.quiet_integration.quiet_dialog.as_ref().and_then(|q| {
            let (input, _) = q.new_folder_input.as_ref()?;
            Some(input.read(cx).value().trim().to_string())
        });
        let Some(name) = name.filter(|n| !n.is_empty()) else {
            return;
        };
        let job = self.quiet_integration.quiet_dialog.as_mut().and_then(|q| {
            if q.exporting || q.creating_folder {
                return None;
            }
            let bin = q.cli_bin.clone()?;
            q.creating_folder = true;
            q.error = None;
            let (_, cli_library, parent_in) = resolve_export_target(
                &q.libraries,
                &q.selected_lib_path,
                &q.selected_lib,
                &q.selected_folder,
            );
            Some(Job::QuietCreateFolder {
                bin,
                library: q.selected_lib.clone(),
                library_key: q.selected_lib_path.clone(),
                cli_library,
                parent_in,
                name,
            })
        });
        if let Some(j) = job {
            self.bg.send(j);
            cx.notify();
        }
    }

    /// 统一的导出提交入口（主按钮 / Enter / Cmd+Enter）。
    pub fn submit_quiet_export(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.flush_highlight_note(cx);
        let kinds = self.quiet_selection_kinds();
        let all_images = selection_all_images(&kinds);
        let title_val = self
            .quiet_integration.quiet_dialog
            .as_ref()
            .map(|qd| qd.title_input.read(cx).value().to_string());
        let bilingual = self.settings.translation.export_bilingual.then(|| self.settings.translation.target_lang_code());
        let job = self.quiet_integration.quiet_dialog.as_mut().and_then(|qd| {
            // 已关联状态卡没有「导出」动作，Enter 绝不能误建第二篇文档。
            if qd.linked.is_some() {
                return None;
            }
            if qd.exporting
                || qd.creating_folder
                || qd.new_folder_input.is_some()
                || qd.loading_libs
                || qd.loading_folders
            {
                return None;
            }
            let bin = qd.cli_bin.clone()?;
            if qd.selected_folder.is_empty() {
                return None;
            }
            let (library_root, cli_library, target_in) = resolve_export_target(
                &qd.libraries,
                &qd.selected_lib_path,
                &qd.selected_lib,
                &qd.selected_folder,
            );
            qd.exporting = true;
            qd.error = None;
            Some(Job::QuietCliImport {
                bin,
                ids: qd.ids.clone(),
                target_in,
                title_override: if qd.ids.len() == 1 { title_val } else { None },
                include_highlights: qd.include_highlights && !all_images,
                open_after: qd.open_after,
                library_root,
                cli_library,
                // 单向导出模式：不展示「已关联」状态，历史关联指针也不得静默跳过导出；
                // 每次都按新建文档导出并覆盖旧指针（底层导入逻辑保持原样）。
                relink: qd.relink || !QUIET_TWO_WAY_SYNC_ENABLED,
                target_lang: bilingual.clone(),
            })
        });
        if let Some(j) = job {
            self.bg.send(j);
            cx.notify();
        }
    }

    /// 选定 Quiet 存放目录（与 Obsidian `pick_obsidian_folder` 对称）：收起面板与内联新建。
    pub(super) fn pick_quiet_folder(&mut self, folder: String, cx: &mut Context<Self>) {
        let Some(q) = &mut self.quiet_integration.quiet_dialog else {
            return;
        };
        if q.exporting {
            return;
        }
        q.selected_folder = folder;
        q.folder_picker_open = false;
        q.search_focused = false;
        q.new_folder_input = None;
        q.lib_menu_open = false;
        q.error = None;
        cx.notify();
    }

    /// 切换 Quiet 库（按唯一路径键切换，同名库互不冲突），并收起下拉与内联新建。
    pub(super) fn select_quiet_library(&mut self, lib_key: String, cx: &mut Context<Self>) {
        let job = self.quiet_integration.quiet_dialog.as_mut().and_then(|qd| {
            qd.lib_menu_open = false;
            qd.folder_picker_open = false;
            if qd.exporting || qd.selected_lib_path == lib_key {
                return None;
            }
            let chosen = qd
                .libraries
                .iter()
                .find(|l| library_key(l) == lib_key)
                .cloned()?;
            let cli_library = has_duplicate_library_name(&qd.libraries, &chosen.name)
                .then(|| PathBuf::from(&chosen.path))
                .filter(|p| !p.as_os_str().is_empty());
            qd.selected_lib_path = lib_key.clone();
            begin_library_switch(
                &mut qd.error,
                &mut qd.folders,
                &mut qd.loading_folders,
                &mut qd.selected_lib,
                &mut qd.selected_folder,
                &chosen.name,
            );
            qd.folder_toggled.clear();
            // 切库会换掉父目录上下文：未提交的内联新建一并收口。
            qd.new_folder_input = None;
            qd.creating_folder = false;
            qd.cli_bin.clone().map(|bin| Job::QuietLoadFolders {
                bin,
                library: chosen.name,
                library_key: lib_key,
                cli_library,
            })
        });
        if let Some(job) = job {
            self.bg.send(job);
        }
        cx.notify();
    }
}
