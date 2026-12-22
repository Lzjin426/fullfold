use super::*;

/// 回包库根是否与当前图库匹配；空根表示“未打开库”，绝不当成同库。
pub(crate) fn trash_reply_matches_library(
    current_root: Option<&std::path::Path>,
    reply_root: &std::path::Path,
) -> bool {
    !reply_root.as_os_str().is_empty() && current_root == Some(reply_root)
}

/// 同库且确实删除了至少一项才按真实已删 ID 裁剪撤销栈；部分失败同样生效。
pub(crate) fn trash_done_should_prune(same_lib: bool, deleted_len: usize) -> bool {
    same_lib && deleted_len > 0
}

/// 同库成功，或同库部分成功（已删非空）都要刷新统计与列表；全失败不伪造刷新。
pub(crate) fn trash_done_should_refresh(
    same_lib: bool,
    deleted_len: usize,
    has_error: bool,
) -> bool {
    same_lib && (!has_error || deleted_len > 0)
}

/// 删除失败反馈：部分成功时带真实已删数与失败数，再附原始错误。
pub(crate) fn delete_error_feedback(
    empty_trash: bool,
    deleted: usize,
    failed: usize,
    err: &str,
) -> String {
    if deleted == 0 {
        return err.to_string();
    }
    if failed > 0 {
        if empty_trash {
            crate::i18n::tf(
                "已清空 {ok} 项，{fail} 项未清空：{err}",
                &[
                    ("ok", deleted.to_string()),
                    ("fail", failed.to_string()),
                    ("err", err.to_string()),
                ],
            )
        } else {
            crate::i18n::tf(
                "已彻底删除 {ok} 项，{fail} 项未删除：{err}",
                &[
                    ("ok", deleted.to_string()),
                    ("fail", failed.to_string()),
                    ("err", err.to_string()),
                ],
            )
        }
    } else if empty_trash {
        crate::i18n::tf(
            "已清空 {ok} 项，但未能完成：{err}",
            &[("ok", deleted.to_string()), ("err", err.to_string())],
        )
    } else {
        crate::i18n::tf(
            "已彻底删除 {ok} 项，但未能完成：{err}",
            &[("ok", deleted.to_string()), ("err", err.to_string())],
        )
    }
}

impl AppView {
    fn trash_dialog_busy(&self, empty_trash: bool) -> bool {
        self.modal.dialog.as_ref().is_some_and(|d| {
            d.busy
                && match (&d.kind, empty_trash) {
                    (DialogKind::ConfirmEmptyTrash { .. }, true)
                    | (DialogKind::ConfirmPurge { .. }, false) => true,
                    _ => false,
                }
        })
    }

    pub(crate) fn handle_trash_review(
        &mut self, stamp: String, request_id: u64,
        result: std::result::Result<crate::bg::TrashReview, String>, cx: &mut Context<Self>,
    ) {
        if self.handle_storage_trash_review(&stamp, request_id, &result, cx) {
            return;
        }
        let Some(lib) = self.lib.as_ref().filter(|l| crate::bg::library_stamp(l) == stamp) else { return };
        let Some(d) = self.modal.dialog.as_mut().filter(|d| !d.closing) else { return };
        let DialogKind::ConfirmEmptyTrash { request_id: active, snapshot, .. } = &mut d.kind else { return };
        if *active != request_id { return; }
        d.confirm_selected = false;
        match result {
            Ok(crate::bg::TrashReview::Deleted(done)) => {
                self.handle_empty_trash_done_outcome(lib.root.clone(), done.deleted, done.failed, done.error, cx);
                return;
            }
            Ok(crate::bg::TrashReview::Review(next)) => {
                if snapshot.is_some() {
                    d.error = Some(crate::i18n::t("回收站已变化，请重新确认").into());
                }
                *snapshot = Some(std::sync::Arc::new(next));
            }
            Err(error) => {
                *snapshot = None;
                d.error = Some(error);
            }
        }
        d.busy = false;
        cx.notify();
    }

    pub(crate) fn handle_empty_trash_done_outcome(
        &mut self,
        library_root: std::path::PathBuf,
        deleted: Vec<ItemId>,
        failed: usize,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.handle_trash_op_done(library_root, deleted, failed, error, true, cx);
    }

    /// 彻底删除真实回包：同库按实际已删 ID 裁剪撤销并刷新（含部分成功），
    /// 保留同一撤销动作中仍存活的条目与其他无关撤销；部分失败准确展示删/失数量。
    pub(crate) fn handle_purge_done(
        &mut self,
        library_root: std::path::PathBuf,
        deleted: Vec<ItemId>,
        failed: usize,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.handle_trash_op_done(library_root, deleted, failed, error, false, cx);
    }

    fn handle_trash_op_done(
        &mut self,
        library_root: std::path::PathBuf,
        deleted: Vec<ItemId>,
        failed: usize,
        error: Option<String>,
        empty_trash: bool,
        cx: &mut Context<Self>,
    ) {
        let current_root = self.lib.as_ref().map(|lib| lib.root.clone());
        let reply_root_empty = library_root.as_os_str().is_empty();
        let same_lib = trash_reply_matches_library(current_root.as_deref(), &library_root);
        let has_error = error.is_some();
        let deleted_len = deleted.len();
        if same_lib && !deleted.is_empty() {
            for id in &deleted {
                self.evict_item_thumbnails(id, cx);
            }
        }
        if trash_done_should_prune(same_lib, deleted_len) {
            crate::app::undo_actions::prune_undo_stack_for_deleted_ids(
                &mut self.undo_stack,
                &deleted,
            );
        }
        if trash_done_should_refresh(same_lib, deleted_len, has_error) {
            self.refresh_stats();
            self.refresh_clip_images_after_op(
                if empty_trash { "empty_trash" } else { "purge" },
                cx,
            );
            self.request_query(true);
        }
        if let Some(msg) = error {
            // 迟到错库回包忽略；无库/空根错误仍需明确反馈。
            if reply_root_empty || same_lib || current_root.is_none() {
                let detail = if same_lib {
                    delete_error_feedback(empty_trash, deleted_len, failed, &msg)
                } else {
                    msg
                };
                if self.trash_dialog_busy(empty_trash) {
                    if let Some(d) = self.modal.dialog.as_mut() {
                        d.busy = false;
                        d.error = Some(detail);
                    }
                } else {
                    let partial = same_lib && deleted_len > 0;
                    let (key, title) = match (empty_trash, partial) {
                        (true, true) => (
                            "empty-trash-partial",
                            crate::i18n::t("部分回收站条目未清空"),
                        ),
                        (true, false) => ("empty-trash-failed", crate::i18n::t("清空回收站失败")),
                        (false, true) => ("purge-partial", crate::i18n::t("部分素材未彻底删除")),
                        (false, false) => ("op-failed", crate::i18n::t("操作未完成")),
                    };
                    self.notify_important(key, title, detail, true, None);
                }
                cx.notify();
            }
            return;
        }
        if !same_lib {
            return;
        }
        if self.trash_dialog_busy(empty_trash) {
            self.close_dialog();
        }
        let notice = crate::i18n::tf(
            "已彻底删除 {n} 项素材",
            &[("n", deleted_len.to_string())],
        );
        self.show_notice(notice);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[::core::prelude::v1::test]
    fn trash_done_prunes_and_refreshes_only_matching_actual_deletions() {
        assert!(trash_reply_matches_library(Some(Path::new("/lib/a")), Path::new("/lib/a")));
        assert!(!trash_reply_matches_library(Some(Path::new("/lib/a")), Path::new("/lib/b")));
        assert!(!trash_reply_matches_library(Some(Path::new("/lib/a")), Path::new("")));
        assert!(trash_done_should_prune(true, 2));
        assert!(!trash_done_should_prune(false, 2));
        assert!(!trash_done_should_prune(true, 0));
        assert!(trash_done_should_refresh(true, 1, true));
        assert!(trash_done_should_refresh(true, 0, false));
        assert!(!trash_done_should_refresh(true, 0, true));
        assert!(!trash_done_should_refresh(false, 2, false));
    }

    #[::core::prelude::v1::test]
    fn delete_error_feedback_reports_actual_deleted_and_failed_counts() {
        let partial = delete_error_feedback(true, 2, 1, "boom");
        assert!(partial.contains('2') && partial.contains('1') && partial.contains("boom"));
        let purge = delete_error_feedback(false, 3, 2, "denied");
        assert!(purge.contains('3') && purge.contains('2') && purge.contains("denied"));
        assert_eq!(delete_error_feedback(false, 0, 4, "raw"), "raw");
    }
}
