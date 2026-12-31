//! 网页演示版（wasm）的后台任务答复与静默任务清单。

use super::*;

/// 网页演示版应静默忽略的后台任务：旧库正文回填、扫描 / 探测 / 自动同步等
/// 非用户主动触发的任务。浏览器里没有对应执行环境，但绝不能把「不可用」当
/// 提示弹给用户（进入网页演示版后库挂载会自动发 BodyBackfill，误报即源于此）。
///
/// `SeedDevSamples` 在 wasm 目标下本身被编译期裁掉（只在桌面开发版构造），
/// 这里在它存在的桌面构建里也显式归入静默任务，防止未来放开 wasm 时回退。
pub(crate) fn web_silent_job(job: &Job) -> bool {
    if matches!(
        job,
        Job::BodyBackfill
            | Job::PaletteBackfill
            | Job::Rescan
            | Job::VideoEnginesStatus
            | Job::QuietSyncScan { .. }
            | Job::QuietSyncDoc { .. }
            | Job::QuietGalleryScan { .. }
            | Job::EagleCatalogDrop { .. }
            | Job::ExternalRepoCountScan { .. }
            | Job::QuietThumb { .. }
            | Job::ClipImageThumb { .. }
            | Job::ApplePhotosRequestPermission
            | Job::ApplePhotosCheck { .. }
            | Job::ApplePhotosAlbums { .. }
            | Job::ApplePhotosImportedIds { .. }
            | Job::ApplePhotosAutoThumb { .. }
            | Job::ApplePhotosPreview { .. }
            | Job::ApplePhotosVideoPrepare { .. }
            | Job::ApplePhotosImport { .. }
            | Job::QuietApplyRemote { .. }
            | Job::QuietPushNotes { .. }
            | Job::CleanupVideoPartials(_)
    ) {
        return true;
    }
    #[cfg(all(fullfold_dev_edition, not(target_family = "wasm")))]
    if matches!(job, Job::SeedDevSamples { .. }) {
        return true;
    }
    false
}

/// 网页演示的 Worker：把需要桌面能力的 Job 统一答复为友好提示。
#[cfg(target_family = "wasm")]
impl Worker {
    pub(super) fn run_web(&mut self, job: &Job) -> bool {
        let web_quiet = crate::i18n::t("网页演示版不支持导出到 Quiet（演示专注图库与阅读体验）");
        // 后台静默任务直接 no-op：绝不能落到下面的兜底分支弹「该操作不可用」。
        if web_silent_job(job) {
            return true;
        }
        if translation_web::reply_web_translation(job, &self.tx) {
            return true;
        }
        match job {
            Job::Open { .. } => {
                let _ = self
                    .tx
                    .send(Msg::Opened(Err(crate::i18n::t("网页演示版只有内置演示图库").into())));
            }
            Job::RevealInFinder(_) => {
                let _ = self
                    .tx
                    .send(Msg::Notice(crate::i18n::t("网页演示版不支持在文件管理器中定位").into()));
            }
            Job::OpenExternal(_) | Job::OpenVideo(_) => {
                let _ = self
                    .tx
                    .send(Msg::Notice(crate::i18n::t("网页演示版不支持用系统应用打开原图").into()));
            }
            Job::Export { .. } => {
                let _ = self
                    .tx
                    .send(Msg::Notice(crate::i18n::t("网页演示版不支持导出原图").into()));
            }
            Job::OpenPath(_) => {
                let _ = self
                    .tx
                    .send(Msg::Notice(crate::i18n::t("网页演示版不支持打开本地文件").into()));
            }
            Job::QuietLoadLibraries => {
                let _ = self
                    .tx
                    .send(Msg::QuietLibraries(Err(web_quiet.into())));
            }
            Job::ExternalPresetDiscover(preset) => {
                let _ = self.tx.send(Msg::ExternalPresetCandidates {
                    preset: *preset,
                    result: Ok(Vec::new()),
                });
            }
            Job::QuietLoadFolders { library_key, .. } => {
                let _ = self.tx.send(Msg::QuietFolders {
                    library_key: library_key.clone(),
                    result: Err(web_quiet.into()),
                });
            }
            Job::QuietCreateFolder {
                library,
                library_key,
                cli_library,
                ..
            } => {
                let _ = self.tx.send(Msg::QuietFolderCreated {
                    library: library.clone(),
                    library_key: library_key.clone(),
                    cli_library: cli_library.clone(),
                    result: Err(web_quiet.into()),
                });
            }
            Job::QuietCliImport { .. } => {
                let _ = self.tx.send(Msg::QuietCliDone(Err(web_quiet.into())));
            }
            Job::ObsidianExport { .. } => {
                let _ = self
                    .tx
                    .send(Msg::ObsidianExportDone(Err(web_quiet.into())));
            }
            Job::PdfExport { .. } => {
                let _ = self
                    .tx
                    .send(Msg::PdfExportDone(Err(web_quiet.into())));
            }
            Job::ObsidianLoadFolders { vault_root } => {
                let _ = self.tx.send(Msg::ObsidianFolders {
                    vault_root: vault_root.clone(),
                    result: Err(web_quiet.into()),
                });
            }
            Job::ObsidianCreateFolder { vault_root, .. } => {
                let _ = self.tx.send(Msg::ObsidianFolderCreated {
                    vault_root: vault_root.clone(),
                    result: Err(web_quiet.into()),
                });
            }
            Job::QuietExport { .. } => {
                let _ = self.tx.send(Msg::QuietDone(Err(web_quiet.into())));
            }
            Job::SaveCapture { reply, .. } => {
                let _ = reply.send(Err(crate::i18n::t("网页演示版不支持浏览器扩展捕获").into()));
            }
            _ => return false,
        }
        true
    }
}


