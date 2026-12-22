//! 图库迁移 / 整库导出的后台执行与摘要转换（桌面端）。

use super::*;
use crate::state::migration::{
    MigrationIssueView, MigrationProgressView, MigrationResultView, MigrationScanView,
};
use fullfold_core::folder_import::{
    EagleImportOptions, EagleScan, FolderImportOptions, FolderScan, MigrationPhase,
    MigrationReport,
};
use fullfold_core::library_export::{ExportScan, LibraryExportOptions, LibraryExportReport};

fn phase_name(phase: MigrationPhase) -> &'static str {
    match phase {
        MigrationPhase::Scanning => "scanning",
        MigrationPhase::Copying => "copying",
        MigrationPhase::Metadata => "metadata",
        MigrationPhase::Verifying => "verifying",
        MigrationPhase::Packaging => "packaging",
        MigrationPhase::Done => "done",
    }
}

fn issues(items: &[fullfold_core::folder_import::MigrationIssue]) -> Vec<MigrationIssueView> {
    items
        .iter()
        .map(|issue| MigrationIssueView {
            name: issue.name.clone(),
            reason: issue.reason.clone(),
        })
        .collect()
}

fn folder_scan_view(scan: FolderScan) -> MigrationScanView {
    MigrationScanView {
        folders: scan
            .folders
            .into_iter()
            .map(|line| (line.name, line.count))
            .collect(),
        media_files: scan.media_files,
        total_bytes: scan.total_bytes,
        estimated_files: scan.media_files,
        estimated_duplicates: scan.estimated_duplicates,
        skipped_files: scan.skipped_files,
        skipped_deleted: 0,
        library_name: None,
        issues: issues(&scan.issues),
        free_bytes: scan.free_bytes,
        required_bytes: scan.required_bytes,
        insufficient_space: scan.insufficient_space,
    }
}

fn eagle_scan_view(scan: EagleScan) -> MigrationScanView {
    MigrationScanView {
        folders: scan
            .folders
            .into_iter()
            .map(|line| (line.name, line.count))
            .collect(),
        media_files: scan.media_files,
        total_bytes: scan.total_bytes,
        estimated_files: scan.media_files,
        estimated_duplicates: scan.estimated_duplicates,
        skipped_files: scan.skipped_other,
        skipped_deleted: scan.skipped_deleted,
        library_name: Some(scan.library_name),
        issues: issues(&scan.issues),
        free_bytes: scan.free_bytes,
        required_bytes: scan.required_bytes,
        insufficient_space: scan.insufficient_space,
    }
}

fn export_scan_view(scan: ExportScan) -> MigrationScanView {
    let media_files = scan.items;
    let estimated_files = scan.total_files;
    MigrationScanView {
        folders: scan
            .folders
            .into_iter()
            .map(|line| (line.name, line.count))
            .collect(),
        media_files,
        total_bytes: scan.total_bytes,
        estimated_files,
        estimated_duplicates: 0,
        skipped_files: 0,
        skipped_deleted: 0,
        library_name: None,
        issues: issues(&scan.issues),
        free_bytes: scan.free_bytes,
        required_bytes: scan.required_bytes,
        insufficient_space: scan.insufficient_space,
    }
}

fn import_result_view(report: MigrationReport) -> MigrationResultView {
    MigrationResultView {
        imported: report.imported,
        skipped_duplicates: report.skipped_duplicates,
        skipped_unsupported: report.skipped_unsupported,
        failed: report.failed,
        skipped_deleted: report.skipped_deleted,
        folders_created: report.folders_created,
        issues: issues(&report.issues),
        canceled: report.canceled,
        result_dir: report.result_dir,
        elapsed_ms: report.elapsed_ms,
        files: 0,
        bytes: 0,
        markdown_files: 0,
        checksums_written: false,
        zip_path: None,
    }
}

fn export_result_view(report: LibraryExportReport) -> MigrationResultView {
    MigrationResultView {
        imported: report.items,
        skipped_duplicates: 0,
        skipped_unsupported: 0,
        failed: 0,
        skipped_deleted: 0,
        folders_created: 0,
        issues: issues(&report.issues),
        canceled: report.canceled,
        result_dir: report.output_dir,
        elapsed_ms: report.elapsed_ms,
        files: report.files,
        bytes: report.bytes,
        markdown_files: report.markdown_files,
        checksums_written: report.checksums_written,
        zip_path: report.zip_path,
    }
}

fn progress_view(p: fullfold_core::folder_import::MigrationProgress) -> MigrationProgressView {
    MigrationProgressView {
        phase: phase_name(p.phase).to_string(),
        done: p.done,
        total: p.total,
        current: p.current,
        imported: p.imported,
        skipped_duplicates: p.skipped_duplicates,
        failed: p.failed,
        canceling: p.canceling,
    }
}

impl Worker {
    fn migration_backend(&self) -> std::result::Result<&SharedBackend, String> {
        self.backend
            .as_ref()
            .ok_or_else(|| crate::i18n::t("尚未打开储存库").to_string())
    }

    fn migration_gen_current(&self, library_gen: u64) -> bool {
        self.library_generation == library_gen
    }

    pub(super) fn run_migration_ops(&mut self, job: Job) {
        let Job::Migration(MigrationJob {
            request_id,
            library_gen,
            cancel,
            op,
        }) = job
        else {
            return;
        };
        match op {
            MigrationJobOp::ScanFolder { source } => {
                let result = if !self.migration_gen_current(library_gen) {
                    Err(crate::i18n::t("资料库已切换").to_string())
                } else {
                    self.migration_backend().and_then(|b| {
                        b.scan_folder_import(&source, &cancel, &mut |_| {})
                            .map(folder_scan_view)
                            .map_err(err)
                    })
                };
                let _ = self.tx.send(Msg::MigrationScanDone {
                    request_id,
                    library_gen,
                    result,
                });
            }
            MigrationJobOp::ScanEagle { library_root } => {
                let result = if !self.migration_gen_current(library_gen) {
                    Err(crate::i18n::t("资料库已切换").to_string())
                } else {
                    self.migration_backend().and_then(|b| {
                        b.scan_eagle_import(&library_root, &cancel, &mut |_| {})
                            .map(eagle_scan_view)
                            .map_err(err)
                    })
                };
                let _ = self.tx.send(Msg::MigrationScanDone {
                    request_id,
                    library_gen,
                    result,
                });
            }
            MigrationJobOp::ImportFolder {
                source,
                preserve_folders,
                skip_duplicates,
            } => {
                if !self.migration_gen_current(library_gen) {
                    let _ = self.tx.send(Msg::MigrationDone {
                        request_id,
                        library_gen,
                        result: Err(crate::i18n::t("资料库已切换").to_string()),
                    });
                    return;
                }
                let options = FolderImportOptions {
                    source_root: source,
                    preserve_folders,
                    skip_duplicates,
                    target_parent: None,
                };
                let tx = self.tx.clone();
                let result = match self.migration_backend() {
                    Ok(b) => b
                        .import_folder_tree(&options, &cancel, &mut |p| {
                            let _ = tx.send(Msg::MigrationProgress {
                                request_id,
                                library_gen,
                                progress: progress_view(p),
                            });
                        })
                        .map(import_result_view)
                        .map_err(err),
                    Err(e) => Err(e),
                };
                let _ = self.tx.send(Msg::MigrationDone {
                    request_id,
                    library_gen,
                    result,
                });
            }
            MigrationJobOp::ImportEagle {
                library_root,
                skip_duplicates,
                skip_deleted,
            } => {
                if !self.migration_gen_current(library_gen) {
                    let _ = self.tx.send(Msg::MigrationDone {
                        request_id,
                        library_gen,
                        result: Err(crate::i18n::t("资料库已切换").to_string()),
                    });
                    return;
                }
                let options = EagleImportOptions {
                    library_root,
                    root_name: None,
                    skip_duplicates,
                    skip_deleted,
                    target_parent: None,
                };
                let tx = self.tx.clone();
                let result = match self.migration_backend() {
                    Ok(b) => b
                        .import_eagle_library(&options, &cancel, &mut |p| {
                            let _ = tx.send(Msg::MigrationProgress {
                                request_id,
                                library_gen,
                                progress: progress_view(p),
                            });
                        })
                        .map(import_result_view)
                        .map_err(err),
                    Err(e) => Err(e),
                };
                let _ = self.tx.send(Msg::MigrationDone {
                    request_id,
                    library_gen,
                    result,
                });
            }
            MigrationJobOp::ScanExport { dest, markdown } => {
                let result = if !self.migration_gen_current(library_gen) {
                    Err(crate::i18n::t("资料库已切换").to_string())
                } else {
                    self.migration_backend().and_then(|b| {
                        b.scan_library_export(&dest, markdown)
                            .map(export_scan_view)
                            .map_err(err)
                    })
                };
                let _ = self.tx.send(Msg::MigrationScanDone {
                    request_id,
                    library_gen,
                    result,
                });
            }
            MigrationJobOp::Export {
                dest,
                markdown,
                redact_local_paths,
                zip,
            } => {
                if !self.migration_gen_current(library_gen) {
                    let _ = self.tx.send(Msg::MigrationDone {
                        request_id,
                        library_gen,
                        result: Err(crate::i18n::t("资料库已切换").to_string()),
                    });
                    return;
                }
                let options = LibraryExportOptions {
                    markdown,
                    redact_local_paths,
                    zip,
                };
                let tx = self.tx.clone();
                let result = match self.migration_backend() {
                    Ok(b) => b
                        .export_library(&dest, &options, &cancel, &mut |p| {
                            let _ = tx.send(Msg::MigrationProgress {
                                request_id,
                                library_gen,
                                progress: progress_view(p),
                            });
                        })
                        .map(export_result_view)
                        .map_err(err),
                    Err(e) => Err(e),
                };
                let _ = self.tx.send(Msg::MigrationDone {
                    request_id,
                    library_gen,
                    result,
                });
            }
        }
    }
}
