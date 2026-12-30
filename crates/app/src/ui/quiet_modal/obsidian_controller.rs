//! 统一导出弹窗的 Obsidian 控制器。

use super::*;
use fullfold_core::external_source::{vault_from_root, ObsidianVault};

impl AppView {
    // ---------- 控制器 ----------

    pub(crate) fn select_export_obsidian_vault(
        &mut self,
        root: String,
        cx: &mut Context<Self>,
    ) {
        let Some(q) = &mut self.quiet_integration.quiet_dialog else {
            return;
        };
        if q.exporting {
            return;
        }
        q.obsidian.vault_menu_open = false;
        q.obsidian.folder_picker_open = false;
        q.obsidian.error = None;
        if q.obsidian.selected_vault_root == root {
            return;
        }
        q.obsidian.selected_vault_root = root.clone();
        q.obsidian.selected_folder.clear();
        q.obsidian.new_folder_input = None;
        q.obsidian.creating_folder = false;
        q.obsidian.folders.clear();
        q.obsidian.folder_toggled.clear();
        q.obsidian.loading_folders = true;
        self.settings.obsidian_vault = Some(root.clone());
        self.settings.obsidian_folder = None;
        self.save_preferences();
        self.bg.send(Job::ObsidianLoadFolders {
            vault_root: PathBuf::from(root),
        });
        cx.notify();
    }

    pub(crate) fn pick_obsidian_folder(&mut self, folder: String, cx: &mut Context<Self>) {
        let Some(q) = &mut self.quiet_integration.quiet_dialog else {
            return;
        };
        if q.exporting {
            return;
        }
        q.obsidian.selected_folder = folder;
        q.obsidian.folder_picker_open = false;
        q.obsidian.search_focused = false;
        q.obsidian.new_folder_input = None;
        q.obsidian.vault_menu_open = false;
        q.obsidian.error = None;
        cx.notify();
    }

    pub(crate) fn reload_obsidian_vaults(&mut self, cx: &mut Context<Self>) {
        let Some(q) = &mut self.quiet_integration.quiet_dialog else {
            return;
        };
        q.obsidian.loading_vaults = true;
        q.obsidian.error = None;
        q.obsidian.vaults.clear();
        q.obsidian.vault_menu_open = false;
        self.bg.send(Job::ObsidianLoadVaults);
        cx.notify();
    }

    pub(crate) fn pick_obsidian_vault_for_export(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let Some(path) = crate::pick::folder(crate::i18n::t("选择 Obsidian 库文件夹")).await else {
                return;
            };
            let _ = this.update_in(cx, |this, _window, cx| {
                let vault = vault_from_root(path);
                let root = vault.root.to_string_lossy().into_owned();
                if let Some(q) = &mut this.quiet_integration.quiet_dialog {
                    if q.exporting {
                        return;
                    }
                    if !q
                        .obsidian
                        .vaults
                        .iter()
                        .any(|v| v.root == vault.root)
                    {
                        q.obsidian.vaults.push(vault);
                    }
                    q.obsidian.loading_vaults = false;
                    q.obsidian.selected_vault_root = root.clone();
                    q.obsidian.selected_folder.clear();
                    q.obsidian.folder_picker_open = false;
                    q.obsidian.vault_menu_open = false;
                    q.obsidian.error = None;
                    q.obsidian.loading_folders = true;
                    q.obsidian.folders.clear();
                    q.obsidian.folder_toggled.clear();
                    this.settings.obsidian_vault = Some(root.clone());
                    this.settings.obsidian_folder = None;
                    this.save_preferences();
                    this.bg.send(Job::ObsidianLoadFolders {
                        vault_root: PathBuf::from(root),
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn handle_export_obsidian_vaults(
        &mut self,
        vaults: Vec<ObsidianVault>,
    ) {
        let Some(q) = &mut self.quiet_integration.quiet_dialog else {
            return;
        };
        q.obsidian.loading_vaults = false;
        q.obsidian.vaults = vaults;
        if q.obsidian.selected_vault_root.is_empty()
            && !self.settings.obsidian_vault.as_deref().unwrap_or("").is_empty()
        {
            q.obsidian.selected_vault_root = self.settings.obsidian_vault.clone().unwrap_or_default();
        }
        let chosen = q
            .obsidian
            .selected_vault()
            .map(|v| v.root.clone())
            .or_else(|| q.obsidian.vaults.first().map(|v| v.root.clone()));
        let root = match chosen {
            Some(root) => root,
            None => {
                q.obsidian.selected_vault_root.clear();
                q.obsidian.folders.clear();
                q.obsidian.folder_toggled.clear();
                q.obsidian.selected_folder.clear();
                return;
            }
        };
        let root_text = root.to_string_lossy().into_owned();
        let changed = q.obsidian.selected_vault_root != root_text;
        q.obsidian.selected_vault_root = root_text.clone();
        if changed {
            q.obsidian.selected_folder.clear();
        }
        if let Some(pref) = self.settings.obsidian_folder.clone() {
            if q.obsidian.selected_folder.is_empty() {
                q.obsidian.selected_folder = pref;
            }
        }
        q.obsidian.loading_folders = true;
        q.obsidian.error = None;
        self.bg.send(Job::ObsidianLoadFolders { vault_root: root });
    }

    pub(crate) fn handle_obsidian_folders(
        &mut self,
        vault_root: PathBuf,
        result: std::result::Result<Vec<String>, String>,
    ) {
        let Some(q) = &mut self.quiet_integration.quiet_dialog else {
            return;
        };
        if q.obsidian.selected_vault_root != vault_root.to_string_lossy() {
            return;
        }
        q.obsidian.loading_folders = false;
        match result {
            Ok(folders) => {
                let valid = q.obsidian.selected_folder.is_empty()
                    || folders.iter().any(|f| f == &q.obsidian.selected_folder);
                if !valid {
                    q.obsidian.selected_folder.clear();
                }
                q.obsidian.folders = folders;
            }
            Err(e) => q.obsidian.error = Some(e),
        }
    }

    pub(crate) fn start_obsidian_new_folder_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(q) = self.quiet_integration.quiet_dialog.as_ref() else {
            return;
        };
        if q.exporting || q.obsidian.creating_folder {
            return;
        }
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
            if let Some(q) = &mut this.quiet_integration.quiet_dialog {
                q.obsidian.pending_new_folder_name = Some(name);
            }
            this.submit_obsidian_new_folder(cx);
        });
        if let Some(q) = &mut self.quiet_integration.quiet_dialog {
            q.obsidian.new_folder_input = Some((input, sub));
            q.obsidian.creating_folder = false;
            q.obsidian.folder_picker_open = true;
            q.obsidian.vault_menu_open = false;
            q.obsidian.error = None;
        }
        cx.notify();
    }

    pub(crate) fn cancel_obsidian_new_folder(&mut self) {
        if let Some(q) = &mut self.quiet_integration.quiet_dialog {
            q.obsidian.new_folder_input = None;
            q.obsidian.creating_folder = false;
            q.obsidian.pending_new_folder_name = None;
        }
    }

    pub(crate) fn submit_obsidian_new_folder(&mut self, cx: &mut Context<Self>) {
        let name = self.quiet_integration.quiet_dialog.as_mut().and_then(|q| {
            if let Some(name) = q.obsidian.pending_new_folder_name.take() {
                return Some(name);
            }
            let (input, _) = q.obsidian.new_folder_input.as_ref()?;
            let text = input.read(cx).value().trim().to_string();
            (!text.is_empty()).then_some(text)
        });
        let Some(name) = name else {
            return;
        };
        let job = self.quiet_integration.quiet_dialog.as_mut().and_then(|q| {
            if q.exporting || q.obsidian.creating_folder {
                return None;
            }
            let root = q.obsidian.selected_vault_root.clone();
            if root.is_empty() {
                return None;
            }
            q.obsidian.creating_folder = true;
            q.obsidian.error = None;
            Some(Job::ObsidianCreateFolder {
                vault_root: PathBuf::from(root),
                parent: q.obsidian.selected_folder.clone(),
                name,
            })
        });
        if let Some(job) = job {
            self.bg.send(job);
            cx.notify();
        }
    }

    pub(crate) fn handle_obsidian_folder_created(
        &mut self,
        vault_root: PathBuf,
        result: std::result::Result<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(q) = &mut self.quiet_integration.quiet_dialog else {
            return;
        };
        if q.obsidian.selected_vault_root != vault_root.to_string_lossy() {
            return;
        }
        q.obsidian.creating_folder = false;
        match result {
            Ok(created) => {
                q.obsidian.new_folder_input = None;
                q.obsidian.pending_new_folder_name = None;
                q.obsidian.error = None;
                q.obsidian.selected_folder = created;
                q.obsidian.search_text.clear();
                q.obsidian.folder_toggled.clear();
                let input = q.obsidian.search_input.clone();
                input.update(cx, |st, cx| st.set_value("", window, cx));
                let fh = input.read(cx).focus_handle(cx);
                fh.focus(window, cx);
                q.obsidian.loading_folders = true;
                self.bg.send(Job::ObsidianLoadFolders { vault_root });
            }
            Err(e) => q.obsidian.error = Some(e),
        }
    }

    pub(crate) fn submit_obsidian_export(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.flush_highlight_note(cx);
        let kinds = self.quiet_selection_kinds();
        let all_images = selection_all_images(&kinds);
        let title_val = self
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .map(|qd| qd.title_input.read(cx).value().to_string())
            .unwrap_or_default();
        let bilingual = self.settings.translation.export_bilingual.then(|| self.settings.translation.target_lang_code());
        let job = self.quiet_integration.quiet_dialog.as_mut().and_then(|qd| {
            if qd.linked.is_some()
                || qd.exporting
                || qd.obsidian.creating_folder
                || qd.obsidian.new_folder_input.is_some()
                || qd.obsidian.loading_vaults
                || qd.obsidian.loading_folders
            {
                return None;
            }
            let root = qd.obsidian.selected_vault_root.clone();
            if root.is_empty() {
                qd.obsidian.error = Some(crate::i18n::t("请先选择 Obsidian 目标仓库").to_string());
                return None;
            }
            let single = qd.ids.len() == 1;
            let title_override = if single {
                let trimmed = title_val.trim();
                // 标题原文用于 frontmatter；非法文件名字符由核心落盘时单独清洗。
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            } else {
                None
            };
            qd.exporting = true;
            qd.error = None;
            qd.obsidian.error = None;
            qd.export_done = 0;
            qd.export_total = qd.ids.len();
            qd.export_current.clear();
            Some(Job::ObsidianExport {
                ids: qd.ids.clone(),
                vault_root: PathBuf::from(root),
                note_folder: qd.obsidian.selected_folder.clone(),
                include_highlights: qd.include_highlights && !all_images,
                open_after: qd.open_after,
                title_override,
                plain_folder: false,
                target_lang: bilingual.clone(),
            })
        });
        if let Some(job) = job {
            self.bg.send(job);
        }
        cx.notify();
    }

    pub(crate) fn handle_obsidian_export_done(
        &mut self,
        result: std::result::Result<String, String>,
    ) {
        if let Some(q) = &mut self.quiet_integration.quiet_dialog {
            q.export_done = 0;
            q.export_total = 0;
            q.export_current.clear();
        }
        match result {
            Ok(msg) => {
                crate::telemetry::increment("export_obsidian");
                if let Some(q) = &self.quiet_integration.quiet_dialog {
                    if q.target == ExportTarget::Obsidian {
                        self.settings.obsidian_vault = Some(q.obsidian.selected_vault_root.clone());
                        self.settings.obsidian_folder = Some(q.obsidian.selected_folder.clone());
                    }
                    self.settings.export_target = Some(q.target.as_str().to_string());
                    self.settings.quiet_include_highlights = q.include_highlights;
                    self.save_preferences();
                }
                self.quiet_integration.quiet_dialog = None;
                self.show_notice(msg);
            }
            Err(e) => {
                if let Some(q) = &mut self.quiet_integration.quiet_dialog {
                    q.exporting = false;
                    q.obsidian.error = Some(e);
                    q.error = None;
                } else {
                    self.notify_important(
                        "obsidian-export",
                        crate::i18n::t("导出到 Obsidian 失败"),
                        e,
                        true,
                        None,
                    );
                }
            }
        }
    }
}

impl AppView {
    /// 顶部极轻目标切换：Quiet ↔ Obsidian ↔ 文件夹共享弹窗外壳，标题与目录各目标独立。
    pub fn switch_export_target(
        &mut self,
        target: ExportTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut send_quiet = false;
        let mut send_vaults = false;
        let mut folders_root: Option<PathBuf> = None;
        let mut restore_title: Option<(Entity<InputState>, String)> = None;
        {
            let Some(q) = &mut self.quiet_integration.quiet_dialog else {
                return;
            };
            if q.exporting || q.target == target {
                return;
            }
            let prev_ix = q.target.index();
            let next_ix = target.index();
            if q.ids.len() == 1 {
                q.target_titles[prev_ix] = q.title_input.read(cx).value().to_string();
                let next_val = q.target_titles[next_ix].clone();
                restore_title = Some((q.title_input.clone(), next_val));
            }
            q.target = target;
            q.obsidian.folder_picker_open = false;
            q.obsidian.vault_menu_open = false;
            q.obsidian.new_folder_input = None;
            q.obsidian.creating_folder = false;
            q.lib_menu_open = false;
            q.folder_picker_open = false;
            q.new_folder_input = None;
            q.creating_folder = false;
            q.error = None;
            q.obsidian.error = None;
            match target {
                ExportTarget::Quiet => {
                    if q.cli_bin.is_none() {
                        q.cli_bin = crate::quiet_cli::find_quiet_bin();
                    }
                    if q.libraries.is_empty() && !q.loading_libs {
                        q.loading_libs = true;
                        send_quiet = true;
                    }
                }
                ExportTarget::Obsidian => {
                    if q.obsidian.vaults.is_empty() && !q.obsidian.loading_vaults {
                        q.obsidian.loading_vaults = true;
                        send_vaults = true;
                    } else if !q.obsidian.selected_vault_root.is_empty()
                        && q.obsidian.folders.is_empty()
                        && !q.obsidian.loading_folders
                    {
                        q.obsidian.loading_folders = true;
                        folders_root = Some(PathBuf::from(q.obsidian.selected_vault_root.clone()));
                    }
                }
                ExportTarget::Folder | ExportTarget::Pdf => {}
            }
        }
        if let Some((input, next_val)) = restore_title {
            input.update(cx, |st, cx| st.set_value(next_val, window, cx));
        }
        let phase = target.index() as f32;
        self.presentation
            .export_target_slide
            .set(phase, (cx.reduce_motion() || !crate::motion::ui_motion_enabled()), web_time::Instant::now());
        self.settings.export_target = Some(target.as_str().to_string());
        self.save_preferences();
        if send_quiet {
            self.bg.send(Job::QuietLoadLibraries);
        }
        if send_vaults {
            self.bg.send(Job::ObsidianLoadVaults);
        }
        if let Some(vault_root) = folders_root {
            self.bg.send(Job::ObsidianLoadFolders { vault_root });
        }
        cx.notify();
    }

    /// 点击浮层外侧空白区域时收起当前展开的仓库 / 目录浮层（与设置页语言下拉一致）。
    pub(super) fn close_export_popovers(&mut self) -> bool {
        let Some(q) = &mut self.quiet_integration.quiet_dialog else {
            return false;
        };
        if q.exporting {
            return false;
        }
        let mut changed = false;
        if q.lib_menu_open {
            q.lib_menu_open = false;
            changed = true;
        }
        if q.folder_picker_open {
            q.folder_picker_open = false;
            changed = true;
        }
        if q.new_folder_input.is_some() {
            q.new_folder_input = None;
            q.creating_folder = false;
            changed = true;
        }
        if q.obsidian.vault_menu_open {
            q.obsidian.vault_menu_open = false;
            changed = true;
        }
        if q.obsidian.folder_picker_open {
            q.obsidian.folder_picker_open = false;
            changed = true;
        }
        if q.obsidian.new_folder_input.is_some() {
            q.obsidian.new_folder_input = None;
            q.obsidian.creating_folder = false;
            q.obsidian.pending_new_folder_name = None;
            changed = true;
        }
        if changed {
            q.search_focused = false;
            q.obsidian.search_focused = false;
        }
        changed
    }

    /// 统一提交入口：按当前目标路由到 Quiet 或 Obsidian。
    pub fn submit_active_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self
            .quiet_integration
            .quiet_dialog
            .as_ref()
            .map(|q| q.target);
        match target {
            Some(ExportTarget::Quiet) => self.submit_quiet_export(window, cx),
            Some(ExportTarget::Obsidian) => self.submit_obsidian_export(window, cx),
            Some(ExportTarget::Folder) => self.submit_folder_export(cx),
            Some(ExportTarget::Pdf) => self.submit_pdf_export(window, cx),
            None => {}
        }
    }
}
