//! Quiet export controller.

use super::*;

impl AppView {
    pub fn open_quiet_export_dialog(
        &mut self,
        ids: Vec<ItemId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ids.is_empty() {
            return;
        }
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
                .unwrap_or_else(|| "未命名剪藏".to_string())
        } else {
            format!("批量导出 {} 条", ids.len())
        };

        let title_input = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder("文档标题");
            st.set_value(default_title, window, cx);
            st
        });
        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("筛选 Quiet 文件夹（支持关键词）…"));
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

        self.quiet_integration.quiet_dialog = Some(QuietExportDialog {
            ids: ids.clone(),
            title_input,
            search_input,
            search_text: String::new(),
            title_focused: false,
            search_focused: false,
            _subs: vec![title_sub, search_sub],
            cli_bin: crate::quiet_cli::find_quiet_bin(),
            loading_libs: true,
            loading_folders: false,
            exporting: false,
            creating_folder: false,
            error: None,
            libraries: Vec::new(),
            selected_lib: self.settings.quiet_library.clone().unwrap_or_default(),
            folders: Vec::new(),
            selected_folder: self.settings.quiet_folder.clone().unwrap_or_default(),
            include_highlights: self.settings.quiet_include_highlights,
            open_after: true,
            lib_menu_open: false,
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
            export_done: 0,
            export_total: 0,
            export_current: String::new(),
        });
        // 单篇「已关联」文章：直接进状态卡，不需要库列表；失联状态显示「重新关联」。
        if ids.len() == 1 {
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
        self.bg.send(Job::QuietLoadLibraries);
        cx.notify();
    }

    /// 失联后重新关联：把状态卡切回普通导出表单（新建文档并重建关联）。
    pub fn begin_quiet_relink(&mut self, cx: &mut Context<Self>) {
        let send = {
            let Some(q) = &mut self.quiet_integration.quiet_dialog else {
                return;
            };
            q.linked = None;
            q.lost = false;
            q.relink = true;
            q.error = None;
            q.libraries.clear();
            q.folders.clear();
            q.cli_bin = crate::quiet_cli::find_quiet_bin();
            q.loading_libs = q.cli_bin.is_some();
            if q.cli_bin.is_none() {
                q.error = Some(CLI_MISSING_HELP.to_string());
                false
            } else {
                true
            }
        };
        if send {
            self.bg.send(Job::QuietLoadLibraries);
        }
        cx.notify();
    }

    /// 失联后「重新指定已有文档」：展开搜索框，按标题/正文找回原文档。
    pub fn begin_quiet_link_existing(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(q) = &mut self.quiet_integration.quiet_dialog else {
            return;
        };
        q.link_existing = true;
        q.link_error = None;
        q.relink = true;
        if q.link_input.is_none() {
            let input = cx.new(|cx| {
                InputState::new(window, cx).placeholder("搜索 Quiet 里的文档标题或正文…")
            });
            let sub = cx.subscribe_in(
                &input,
                window,
                |this, ent, ev: &InputEvent, window, cx| {
                    match ev {
                        InputEvent::Change => {
                            if let Some(q) = &mut this.quiet_integration.quiet_dialog {
                                q.link_query = ent.read(cx).value().to_string();
                            }
                        }
                        InputEvent::PressEnter { .. } => {
                            this.search_quiet_docs(cx);
                        }
                        _ => return,
                    }
                    let _ = window;
                    cx.notify();
                },
            );
            if let Some(q) = &mut self.quiet_integration.quiet_dialog {
                q.link_input = Some((input, sub));
            }
        }
        cx.notify();
    }

    /// 搜索 Quiet 已有文档（失联重连第一步）。
    pub fn search_quiet_docs(&mut self, cx: &mut Context<Self>) {
        let job = self.quiet_integration.quiet_dialog.as_mut().and_then(|q| {
            let query = q.link_query.trim().to_string();
            if query.is_empty() || q.link_loading {
                return None;
            }
            let bin = q.cli_bin.clone()?;
            let library = q
                .linked
                .as_ref()
                .map(|d| PathBuf::from(&d.library_path))
                .filter(|p| !p.as_os_str().is_empty())
                .or_else(|| {
                    q.libraries
                        .iter()
                        .find(|l| l.name == q.selected_lib)
                        .map(|l| PathBuf::from(&l.path))
                });
            q.link_loading = true;
            q.link_error = None;
            Some(Job::QuietSearchDocs {
                bin,
                library,
                query,
            })
        });
        if let Some(job) = job {
            self.bg.send(job);
            cx.notify();
        }
    }

    pub fn handle_quiet_docs_found(
        &mut self,
        result: std::result::Result<Vec<crate::quiet_cli::QuietDocHit>, String>,
    ) {
        let Some(q) = &mut self.quiet_integration.quiet_dialog else {
            return;
        };
        q.link_loading = false;
        match result {
            Ok(hits) => {
                q.link_error = None;
                q.link_results = hits;
            }
            Err(e) => {
                q.link_error = Some(e);
                q.link_results.clear();
            }
        }
    }

    /// 选中一篇已有文档：直接重绑关联，不动文档内容。
    pub fn link_quiet_doc_hit(
        &mut self,
        hit: crate::quiet_cli::QuietDocHit,
        cx: &mut Context<Self>,
    ) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        let job = self.quiet_integration.quiet_dialog.as_mut().and_then(|q| {
            let id = q.ids.first().cloned()?;
            let library = hit.path.split('/').next().unwrap_or_default().to_string();
            let library_path = q
                .linked
                .as_ref()
                .map(|d| d.library_path.clone())
                .or_else(|| {
                    q.libraries
                        .iter()
                        .find(|l| l.name == q.selected_lib)
                        .map(|l| l.path.clone())
                })
                .unwrap_or_default();
            q.link_loading = true;
            q.link_error = None;
            Some(Job::QuietLinkDoc {
                id,
                doc: crate::api::QuietDoc {
                    library,
                    library_path,
                    path: hit.path,
                    last_rev: hit.rev,
                    last_synced_at: now,
                    synced_note_ids: Vec::new(),
                    pending: Vec::new(),
                },
            })
        });
        if let Some(job) = job {
            self.bg.send(job);
            cx.notify();
        }
    }

    pub fn handle_quiet_doc_linked(
        &mut self,
        id: ItemId,
        result: std::result::Result<crate::api::Item, String>,
    ) {
        let Some(q) = &mut self.quiet_integration.quiet_dialog else {
            return;
        };
        q.link_loading = false;
        match result {
            Ok(item) => {
                q.lost = false;
                q.link_existing = false;
                q.link_results.clear();
                q.link_error = None;
                q.linked = item.quiet_doc.clone();
                self.quiet_integration.quiet_lost.remove(&id);
                self.apply_quiet_doc(&id, item.quiet_doc.clone());
                self.show_notice("已重新关联到 Quiet 文档".to_string());
            }
            Err(e) => q.link_error = Some(e),
        }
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

    /// 分层键盘处理：`escape` 关内联输入 / 关弹窗；`enter` 按 `enter_submits` 规则提交。
    /// 返回 `true` 表示按键已被弹窗消费（捕获阶段据此停掉冒泡）。
    pub fn handle_quiet_dialog_key(
        &mut self,
        key: &str,
        cmd: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some((exporting, new_folder_open, lib_menu_open, input_focused)) =
            self.quiet_integration.quiet_dialog.as_ref().map(|q| {
                (
                    q.exporting,
                    q.new_folder_input.is_some(),
                    q.lib_menu_open,
                    q.title_focused || q.search_focused,
                )
            })
        else {
            return false;
        };
        match key {
            "escape" => {
                match esc_action(exporting, new_folder_open, lib_menu_open) {
                    EscAction::Ignore => {}
                    EscAction::CancelNewFolder => self.cancel_quiet_new_folder(),
                    EscAction::CloseLibMenu => {
                        if let Some(q) = &mut self.quiet_integration.quiet_dialog {
                            q.lib_menu_open = false;
                        }
                    }
                    EscAction::Close => self.close_quiet_export_dialog(),
                }
                cx.notify();
                true
            }
            "enter" => {
                if enter_submits(cmd, input_focused, exporting, new_folder_open) {
                    self.submit_quiet_export(window, cx);
                    true
                } else {
                    // 交给输入框自己处理（中文输入法选词、内联新建目录的 Enter）。
                    false
                }
            }
            _ => false,
        }
    }

    /// 所选条目里已关联 Quiet 的篇数（批量导出会自动跳过）。
    pub(crate) fn quiet_selection_linked_count(&self) -> usize {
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
                if libs.is_empty() {
                    q.error = Some("Quiet 当前没有打开任何库，请先在 Quiet 里添加文件夹。".into());
                    return;
                }
                let Some(chosen) =
                    pick_default_library(&libs, Some(q.selected_lib.as_str()))
                else {
                    q.error = Some(
                        "Quiet 的库目录当前都不可用（可能已被移动或删除），请先在 Quiet 里确认库位置。"
                            .into(),
                    );
                    return;
                };
                q.selected_lib = chosen.clone();
                if !q.selected_folder.starts_with(&format!("{chosen}/"))
                    && q.selected_folder != chosen
                {
                    q.selected_folder = chosen.clone();
                }
                q.error = None;
                q.loading_folders = true;
                self.bg.send(Job::QuietLoadFolders {
                    bin,
                    library: chosen,
                });
            }
            Err(e) => {
                // CLI 探测失败：再探一次 PATH，决定是「未安装」引导还是库读取错误。
                q.cli_bin = crate::quiet_cli::find_quiet_bin();
                q.error = Some(e);
            }
        }
    }

    pub fn handle_quiet_folders(
        &mut self,
        library: String,
        result: std::result::Result<Vec<QuietFolder>, String>,
    ) {
        let Some(q) = &mut self.quiet_integration.quiet_dialog else {
            return;
        };
        if q.selected_lib != library {
            return;
        }
        q.loading_folders = false;
        match result {
            Ok(folders) => {
                let valid = q.selected_folder == library
                    || folders.iter().any(|f| f.path == q.selected_folder);
                if !valid {
                    q.selected_folder = library;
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
        result: std::result::Result<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut reload: Option<(PathBuf, String)> = None;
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
                    clear_search = true;
                    if let Some(bin) = q.cli_bin.clone() {
                        q.loading_folders = true;
                        reload = Some((bin, library));
                    }
                }
                Err(e) => {
                    // 保留输入框，用户可直接改名重试。
                    q.error = Some(e);
                }
            }
        }
        if let Some((bin, library)) = reload {
            self.bg.send(Job::QuietLoadFolders { bin, library });
        }
        if clear_search {
            if let Some(q) = &self.quiet_integration.quiet_dialog {
                let input = q.search_input.clone();
                input.update(cx, |st, cx| st.set_value("", window, cx));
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
                if let Some(q) = &self.quiet_integration.quiet_dialog {
                    self.settings.quiet_library = Some(q.selected_lib.clone());
                    self.settings.quiet_folder = Some(q.selected_folder.clone());
                    // 重新关联成功：清掉运行时失联标记，提示条与状态卡立即恢复。
                    if q.ids.len() == 1 {
                        self.quiet_integration.quiet_lost.remove(&q.ids[0]);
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
                        "导出到 Quiet 失败",
                        e,
                        true,
                        Some(crate::ui::notifications::NoticeAction::OpenConnections),
                    );
                }
            }
        }
    }

    pub(super) fn start_quiet_new_folder_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("新子文件夹名，Enter 创建"));
        let fh = input.read(cx).focus_handle(cx);
        fh.focus(window, cx);
        let sub = cx.subscribe_in(&input, window, |this, ent, ev: &InputEvent, _, cx| {
            if !matches!(ev, InputEvent::PressEnter { .. }) {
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
                Some(Job::QuietCreateFolder {
                    bin,
                    library: q.selected_lib.clone(),
                    parent_in: q.selected_folder.clone(),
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
            Some(Job::QuietCreateFolder {
                bin,
                library: q.selected_lib.clone(),
                parent_in: q.selected_folder.clone(),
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
            qd.exporting = true;
            qd.error = None;
            Some(Job::QuietCliImport {
                bin,
                ids: qd.ids.clone(),
                target_in: qd.selected_folder.clone(),
                title_override: if qd.ids.len() == 1 { title_val } else { None },
                include_highlights: qd.include_highlights && !all_images,
                open_after: qd.open_after,
                library_root: qd
                    .libraries
                    .iter()
                    .find(|l| l.name == qd.selected_lib)
                    .map(|l| PathBuf::from(&l.path))
                    .filter(|p| !p.as_os_str().is_empty()),
                // 生产路径不传 --library：target_in 自带顶层库名，单库模式会找不到目录。
                cli_library: None,
                relink: qd.relink,
            })
        });
        if let Some(j) = job {
            self.bg.send(j);
            cx.notify();
        }
    }

    /// 切换 Quiet 库：与旧药丸点击同一条真实切库路径，并收起下拉与内联新建。
    pub(super) fn select_quiet_library(&mut self, name: String, cx: &mut Context<Self>) {
        let job = self.quiet_integration.quiet_dialog.as_mut().and_then(|qd| {
            qd.lib_menu_open = false;
            if qd.exporting || qd.selected_lib == name {
                return None;
            }
            begin_library_switch(
                &mut qd.error,
                &mut qd.folders,
                &mut qd.loading_folders,
                &mut qd.selected_lib,
                &mut qd.selected_folder,
                &name,
            );
            // 切库会换掉父目录上下文：未提交的内联新建一并收口。
            qd.new_folder_input = None;
            qd.creating_folder = false;
            qd.cli_bin.clone().map(|bin| Job::QuietLoadFolders {
                bin,
                library: name.clone(),
            })
        });
        if let Some(job) = job {
            self.bg.send(job);
        }
        cx.notify();
    }
}
