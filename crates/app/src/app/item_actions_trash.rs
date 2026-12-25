//! 移入回收站 / 恢复的逐项回包处理（从 item_actions 拆出，避免单文件膨胀）。

use crate::*;

impl AppView {
    pub(crate) fn restore_all_trash(&mut self, cx: &mut Context<Self>) {
        if self.modal.has_pending_restore() { return; }
        let Some(stamp) = self.lib.as_ref().map(crate::bg::library_stamp) else { return };
        let request_id = crate::bg::next_recapture_request_id();
        self.modal.begin_trash_op(crate::state::modal::PendingTrashOp {
            library_stamp: stamp.clone(), request_id, ids: Vec::new(),
            kind: crate::state::modal::TrashOpKind::Restore,
        });
        self.bg.send(Job::RestoreAll { stamp, request_id });
        cx.notify();
    }

    /// 回收站/恢复逐项结果：成功项才进入撤销栈或提示已恢复，失败项保留并明确报错。
    pub(crate) fn handle_trash_restore_done(
        &mut self,
        what: &'static str,
        library_stamp: String,
        request_id: u64,
        succeeded: Vec<ItemId>,
        failed: usize,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let current = self.lib.as_ref().map(crate::bg::library_stamp);
        let Some(pending) = self
            .modal
            .finish_trash_op(current.as_deref(), &library_stamp, request_id)
        else {
            return;
        };
        let changed = !succeeded.is_empty();
        if what == "trash" || pending.kind == crate::state::modal::TrashOpKind::Trash {
            if !succeeded.is_empty() {
                for id in &succeeded {
                    self.broadcast_reader_event(
                        crate::ui::reader_popout::ReaderSyncEvent::Trashed(id.clone()),
                        None,
                        cx,
                    );
                }
                for id in &succeeded {
                    self.evict_item_thumbnails(id, cx);
                }
                let exiting: Vec<String> = succeeded
                    .iter()
                    .filter(|id| self.collection.items.iter().any(|i| &i.id == *id))
                    .cloned()
                    .collect();
                self.presentation.card_exit.begin(exiting, Instant::now());
                self.collection.selection.retain(|s| !succeeded.contains(s));
                self.load_selection();
                self.push_undo_action(UndoAction::Trash {
                    ids: succeeded.clone(),
                });
            }
            self.refresh_stats();
            self.defer_query_after_exit();
            if failed > 0 || error.is_some() {
                let detail = error.unwrap_or_else(|| "未知错误".to_string());
                let title = if succeeded.is_empty() {
                    "移入回收站失败".to_string()
                } else {
                    "部分条目未移入回收站".to_string()
                };
                self.notify_important(
                    "trash-failed",
                    &title,
                    format!("已移入 {} 项，{} 项失败：{detail}", succeeded.len(), failed),
                    true,
                    None,
                );
            } else if !succeeded.is_empty() {
                let count = succeeded.len();
                self.show_undo_notice(crate::i18n::tf(
                    "已将 {count} 项移入回收站",
                    &[("count", format!("{count}"))],
                ));
            }
        } else {
            for id in &succeeded {
                self.broadcast_reader_event(
                    crate::ui::reader_popout::ReaderSyncEvent::Restored(id.clone()),
                    None,
                    cx,
                );
            }
            let failed_ids: Vec<ItemId> = pending
                .ids
                .iter()
                .filter(|id| !succeeded.contains(id))
                .cloned()
                .collect();
            if !failed_ids.is_empty() {
                self.push_undo_action(UndoAction::Trash { ids: failed_ids });
            }
            if failed > 0 || error.is_some() {
                let detail = error.unwrap_or_else(|| "未知错误".to_string());
                let title = if succeeded.is_empty() {
                    "恢复失败".to_string()
                } else {
                    "部分条目未恢复".to_string()
                };
                self.refresh_stats();
                self.request_query(true);
                self.notify_important(
                    "restore-failed",
                    &title,
                    format!("已恢复 {} 项，{} 项失败：{detail}", succeeded.len(), failed),
                    true,
                    None,
                );
            } else {
                let count = succeeded.len();
                self.refresh_stats();
                self.request_query(true);
                self.show_notice(crate::i18n::tf(
                    "已恢复 {count} 项",
                    &[("count", format!("{count}"))],
                ));
            }
        }
        if changed { cloud_note_local_change!(self, cx); }
        cx.notify();
    }

}
