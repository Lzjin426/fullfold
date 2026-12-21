//! 回收站 / 恢复的逐项结果后台执行（拆分自 library_ops，控制文件体量）。

use super::*;

impl Worker {
    pub(super) fn review_trash(
        &self, stamp: String, request_id: u64, expected: Option<std::sync::Arc<TrashSnapshot>>,
    ) {
        let result = self.backend.as_ref()
            .filter(|b| backend_library_stamp(b) == stamp)
            .ok_or_else(|| "资料库已切换".to_string())
            .and_then(|b| {
                if let Some(snapshot) = expected
                    && let Some(done) = b.purge_confirmed(&snapshot).map_err(err)?
                {
                    return Ok(TrashReview::Deleted(done));
                }
                b.trash_snapshot().map(TrashReview::Review).map_err(err)
            });
        let _ = self.tx.send(Msg::TrashReview { stamp, request_id, result });
    }

    /// 执行移入回收站/恢复并回传逐项结果：成功项与失败项分别驱动界面状态与撤销栈。
    pub(super) fn run_tracked_trash_op(&self, restore: bool, ids: Vec<ItemId>, request_id: u64) {
        let what = if restore { "restore" } else { "trash" };
        let (library_stamp, succeeded, failed, error) = match &self.backend {
            Some(b) => {
                let stamp = backend_library_stamp(b);
                let outcome = if restore {
                    b.restore_outcome(&ids)
                } else {
                    b.trash_outcome(&ids)
                };
                match outcome {
                    Ok(outcome) => (
                        stamp,
                        outcome.succeeded,
                        outcome.failed,
                        outcome.error,
                    ),
                    Err(e) => (stamp, Vec::new(), ids.len(), Some(err(e))),
                }
            }
            None => (
                String::new(),
                Vec::new(),
                ids.len(),
                Some(crate::i18n::t("尚未打开储存库").into()),
            ),
        };
        let _ = self.tx.send(Msg::TrashRestoreDone {
            what,
            library_stamp,
            request_id,
            succeeded,
            failed,
            error,
        });
    }

}
