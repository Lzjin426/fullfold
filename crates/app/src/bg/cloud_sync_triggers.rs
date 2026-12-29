//! 自动同步的本地变更触发白名单（只有真正写入图库的 job 才触发联网）。

use super::*;

/// 仅这些会写入图库的 job 完成后才通知自动同步；读取/导航类 job 不触发联网。
pub(super) fn job_marks_local_change(job: &Job) -> bool {
    match job {
        Job::Patch { .. }
        | Job::PatchMediaNotes { .. }
        | Job::PatchMany { .. }
        | Job::RateSelection { .. }
        | Job::Trash(_)
        | Job::TrashTracked { .. }
        | Job::RestoreTracked { .. }
        | Job::Purge(_)
        | Job::EmptyTrash { .. }
        | Job::RestoreAll { .. }
        | Job::CreateFolder { .. }
        | Job::CreateTag { .. }
        | Job::DeleteTag { .. }
        | Job::RenameFolder { .. }
        | Job::SetFolderColor { .. }
        | Job::SetFolderStyle { .. }
        | Job::SetTagStyle { .. }
        | Job::DeleteFolder(_)
        | Job::DeleteEmptyFolder { .. }
        | Job::PatchTagBatch { .. }
        | Job::MoveFolder { .. }
        | Job::ImportInto { .. }
        | Job::SaveCapture { .. }
        | Job::ApplyRecapture { .. }
        | Job::AdoptArticleImage { .. }
        | Job::SaveArticleImageCopy { .. }
        | Job::RestoreAdoptedImage { .. }
        | Job::AdoptClipImages { .. }
        | Job::VideoProbeAndSave { .. }
        | Job::VideoDownload { .. }
        | Job::ApplePhotosImport { .. }
        | Job::Migration(_)
        | Job::QuietApplyRemote { .. }
        | Job::QuietPushNotes { .. }
        | Job::QuietVersionRestore { .. }
        | Job::QuietLinkDoc { .. }
        | Job::QuietUnlink { .. } => true,
        #[cfg(not(target_family = "wasm"))]
        Job::VideoBridgeIntake { .. } | Job::SeedDevSamples { .. } => true,
        _ => false,
    }
}
