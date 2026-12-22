//! 设置 → 磁盘空间后台执行：只读扫描与一键安全清理。

use super::*;

impl Worker {
    pub(super) fn run_storage_ops(&mut self, job: Job) {
        match job {
            Job::StorageUsage => {
                let (stamp, result) = match &self.backend {
                    Some(b) => (
                        backend_library_stamp(b),
                        b.disk_space_report().map_err(super::err),
                    ),
                    None => (
                        String::new(),
                        Err(crate::i18n::t("尚未打开储存库").to_string()),
                    ),
                };
                let _ = self.tx.send(Msg::StorageUsage { stamp, result });
            }
            Job::StorageSafeClean { request_id } => {
                let (stamp, result) = match &self.backend {
                    Some(b) => (
                        backend_library_stamp(b),
                        b.safe_clean().map_err(super::err),
                    ),
                    None => (
                        String::new(),
                        Err(crate::i18n::t("尚未打开储存库").to_string()),
                    ),
                };
                let _ = self
                    .tx
                    .send(Msg::StorageSafeCleanDone { stamp, request_id, result });
            }
            Job::ReleaseOfflineVideos {
                request_id,
                targets,
            } => {
                let (stamp, result) = match &self.backend {
                    Some(b) => (
                        backend_library_stamp(b),
                        b.release_offline_videos(&targets).map_err(super::err),
                    ),
                    None => (
                        String::new(),
                        Err(crate::i18n::t("尚未打开储存库").to_string()),
                    ),
                };
                let _ = self.tx.send(Msg::VideoReleaseDone {
                    stamp,
                    request_id,
                    result,
                });
            }
            _ => {}
        }
    }
}
