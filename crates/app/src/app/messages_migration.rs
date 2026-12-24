//! 图库迁移与整库导出：打开 / 关闭、共享动作分发、后台消息收敛。

use std::sync::atomic::AtomicBool;

use crate::bg::{MigrationJob, MigrationJobOp};
use crate::state::migration::*;
use crate::*;

impl AppView {
    pub(crate) fn open_migration_modal(
        &mut self,
        mode: MigrationMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.lib.is_none() {
            self.show_notice(crate::i18n::t("请先打开一个本地储存库").to_string());
            cx.notify();
            return;
        }
        self.dismiss_transient_overlays();
        self.migration
            .open_modal(mode, self.library.library_generation);
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn close_migration_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.migration.can_close() {
            self.migration.request_cancel();
            cx.notify();
            return;
        }
        self.migration.open = false;
        self.grid_focus.focus(window, cx);
        cx.notify();
    }

    fn next_migration_request(&mut self) -> u64 {
        let next = self.migration.request_id.wrapping_add(1).max(1);
        self.migration.request_id = next;
        next
    }

    #[cfg(not(target_family = "wasm"))]
    fn start_migration_scan(&mut self, cx: &mut Context<Self>) {
        if !self.migration.open || !self.migration.can_pick() {
            return;
        }
        let Some(path) = self.migration.current_path().cloned() else {
            return;
        };
        let request_id = self.next_migration_request();
        let library_gen = self.library.library_generation;
        let cancel = Arc::new(AtomicBool::new(false));
        let op = match (self.migration.mode, self.migration.source) {
            (MigrationMode::Import, MigrationSource::Folder) => {
                MigrationJobOp::ScanFolder { source: path }
            }
            (MigrationMode::Import, MigrationSource::Eagle) => {
                MigrationJobOp::ScanEagle { library_root: path }
            }
            (MigrationMode::Export, _) => MigrationJobOp::ScanExport {
                dest: path,
                markdown: self.migration.markdown,
            },
        };
        let job = Job::Migration(MigrationJob {
            request_id,
            library_gen,
            cancel: cancel.clone(),
            op,
        });
        self.migration.begin_scan(request_id, cancel);
        self.bg.send(job);
        cx.notify();
    }

    #[cfg(target_family = "wasm")]
    fn start_migration_scan(&mut self, cx: &mut Context<Self>) {
        self.show_notice(crate::i18n::t("网页演示版不支持本地导入与整库导出").to_string());
        cx.notify();
    }

    #[cfg(not(target_family = "wasm"))]
    fn start_migration_work(&mut self, cx: &mut Context<Self>) {
        if !self.migration.open || !self.migration.primary_enabled() {
            return;
        }
        let Some(path) = self.migration.current_path().cloned() else {
            return;
        };
        let request_id = self.next_migration_request();
        let library_gen = self.library.library_generation;
        let cancel = Arc::new(AtomicBool::new(false));
        let op = match (self.migration.mode, self.migration.source) {
            (MigrationMode::Import, MigrationSource::Folder) => MigrationJobOp::ImportFolder {
                source: path,
                preserve_folders: self.migration.preserve_folders,
                skip_duplicates: self.migration.skip_duplicates,
            },
            (MigrationMode::Import, MigrationSource::Eagle) => MigrationJobOp::ImportEagle {
                library_root: path,
                skip_duplicates: self.migration.skip_duplicates,
                skip_deleted: true,
            },
            (MigrationMode::Export, _) => MigrationJobOp::Export {
                dest: path,
                markdown: self.migration.markdown,
                redact_local_paths: self.migration.redact,
                zip: self.migration.zip,
            },
        };
        let job = Job::Migration(MigrationJob {
            request_id,
            library_gen,
            cancel: cancel.clone(),
            op,
        });
        self.migration.begin_run(request_id, cancel);
        self.bg.send(job);
        cx.notify();
    }

    #[cfg(target_family = "wasm")]
    fn start_migration_work(&mut self, cx: &mut Context<Self>) {
        self.show_notice(crate::i18n::t("网页演示版不支持本地导入与整库导出").to_string());
        cx.notify();
    }

    pub(crate) fn run_migration_action(
        &mut self,
        action: MigrationAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.migration.open {
            return;
        }
        match action {
            MigrationAction::Close => self.close_migration_modal(window, cx),
            MigrationAction::Cancel => {
                self.migration.request_cancel();
                cx.notify();
            }
            MigrationAction::ModeImport => {
                if self.migration.scanning || self.migration.running {
                    return;
                }
                self.migration.set_mode(MigrationMode::Import);
                if self.migration.current_path().is_some() {
                    #[cfg(not(target_family = "wasm"))]
                    self.start_migration_scan(cx);
                }
                cx.notify();
            }
            MigrationAction::ModeExport => {
                if self.migration.scanning || self.migration.running {
                    return;
                }
                self.migration.set_mode(MigrationMode::Export);
                if self.migration.current_path().is_some() {
                    #[cfg(not(target_family = "wasm"))]
                    self.start_migration_scan(cx);
                }
                cx.notify();
            }
            MigrationAction::SourceFolder => {
                self.migration.set_source(MigrationSource::Folder);
                cx.notify();
            }
            MigrationAction::SourceEagle => {
                self.migration.set_source(MigrationSource::Eagle);
                cx.notify();
            }
            MigrationAction::PickPath => {
                if !self.migration.can_pick() {
                    return;
                }
                let mode = self.migration.mode;
                let source = self.migration.source;
                let library_gen = self.library.library_generation;
                let title = match mode {
                    MigrationMode::Import => match source {
                        MigrationSource::Folder => crate::i18n::t("选择要导入的文件夹"),
                        MigrationSource::Eagle => crate::i18n::t("选择 Eagle 图库文件夹"),
                    },
                    MigrationMode::Export => crate::i18n::t("选择整库导出位置"),
                };
                cx.spawn(async move |this, cx| {
                    let Some(path) = crate::pick::folder(title).await else {
                        return;
                    };
                    let _ = this.update(cx, |this, cx| {
                        if !this.migration.open
                            || this.migration.mode != mode
                            || this.migration.source != source
                            || this.library.library_generation != library_gen
                        {
                            return;
                        }
                        match mode {
                            MigrationMode::Import => this.migration.set_source_path(Some(path)),
                            MigrationMode::Export => this.migration.set_dest_path(Some(path)),
                        }
                        #[cfg(not(target_family = "wasm"))]
                        this.start_migration_scan(cx);
                        cx.notify();
                    });
                })
                .detach();
            }
            MigrationAction::TogglePreserveFolders => {
                self.migration.preserve_folders = !self.migration.preserve_folders;
                cx.notify();
            }
            MigrationAction::ToggleSkipDuplicates => {
                self.migration.skip_duplicates = !self.migration.skip_duplicates;
                cx.notify();
            }
            MigrationAction::ToggleMarkdown => {
                self.migration.markdown = !self.migration.markdown;
                self.migration.invalidate_scan();
                cx.notify();
            }
            MigrationAction::ToggleRedact => {
                self.migration.redact = !self.migration.redact;
                cx.notify();
            }
            MigrationAction::ToggleZip => {
                self.migration.zip = !self.migration.zip;
                cx.notify();
            }
            MigrationAction::Primary => self.start_migration_work(cx),
            MigrationAction::ToggleIssues => {
                self.migration.issues_expanded = !self.migration.issues_expanded;
                cx.notify();
            }
            MigrationAction::RevealResult => {
                if let Some(result) = &self.migration.result {
                    if !result.result_dir.as_os_str().is_empty() {
                        let path = result.result_dir.clone();
                        #[cfg(not(target_family = "wasm"))]
                        self.bg.send(Job::OpenPath(path));
                        #[cfg(target_family = "wasm")]
                        let _ = path;
                    }
                }
            }
            MigrationAction::Again => {
                self.migration.invalidate_scan();
                #[cfg(not(target_family = "wasm"))]
                self.start_migration_scan(cx);
                cx.notify();
            }
        }
    }

    pub(crate) fn handle_migration_key(
        &mut self,
        key: &str,
        shift: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.migration.open {
            return false;
        }
        match self.migration.handle_key(key, shift) {
            MigrationKeyOutcome::None => false,
            MigrationKeyOutcome::Consumed => {
                cx.notify();
                true
            }
            MigrationKeyOutcome::Cancel => {
                cx.notify();
                true
            }
            MigrationKeyOutcome::Close => {
                self.close_migration_modal(window, cx);
                true
            }
            MigrationKeyOutcome::Trigger(action) => {
                self.run_migration_action(action, window, cx);
                true
            }
        }
    }

    pub(crate) fn handle_migration_message(
        &mut self,
        msg: Msg,
        cx: &mut Context<Self>,
    ) {
        match msg {
            Msg::MigrationScanDone {
                request_id,
                library_gen,
                result,
            } => {
                if library_gen != self.library.library_generation
                    || self.migration.library_gen != library_gen
                {
                    return;
                }
                match result {
                    Ok(scan) => self.migration.apply_scan(request_id, scan),
                    Err(error) => self.migration.apply_scan_failed(request_id, error),
                }
                cx.notify();
            }
            Msg::MigrationProgress {
                request_id,
                library_gen,
                progress,
            } => {
                if library_gen != self.library.library_generation
                    || self.migration.library_gen != library_gen
                {
                    return;
                }
                self.migration.apply_progress(request_id, progress);
                cx.notify();
            }
            Msg::MigrationDone {
                request_id,
                library_gen,
                result,
            } => {
                if library_gen != self.library.library_generation
                    || self.migration.library_gen != library_gen
                {
                    return;
                }
                let mode = self.migration.mode;
                match result {
                    Ok(done) => {
                        let imported = done.imported;
                        let canceled = done.canceled;
                        self.migration.apply_result(request_id, done);
                        if mode == MigrationMode::Export || imported > 0 || !canceled {
                            cloud_note_local_change!(self, cx);
                        }
                        if mode == MigrationMode::Import && (imported > 0 || !canceled) {
                            self.refresh_stats();
                            self.request_query(false);
                        }
                    }
                    Err(error) => self.migration.apply_run_failed(request_id, error),
                }
                cx.notify();
            }
            _ => {}
        }
    }
}
