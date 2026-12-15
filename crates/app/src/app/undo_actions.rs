//! 撤销/重做落盘：顶部 Toast 撤销与 Cmd/Ctrl+Z 共用。

use crate::*;

impl AppView {
    /// Toast 上的「撤销」：回滚最近一步删除或状态变更。
    pub fn undo_from_toast(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        if let Some(UndoAction::HighlightsRestore { item_id, .. }) = self.undo_stack.last()
            && !self.highlight_restore_matches_current(item_id)
        {
            self.show_notice(crate::i18n::t("已切换到其他文章，无法撤销该标注").into());
            cx.notify();
            return;
        }
        let Some(action) = self.undo_stack.pop() else {
            return;
        };
        self.apply_undo_action(action, cx);
        self.notices.resolve_undo(crate::i18n::t("已恢复"), now);
        cx.notify();
    }

    /// Cmd/Ctrl+Z：多步撤销（删除 / 归档均可撤回）。返回是否消费了这次按键。
    pub fn undo_last_action(&mut self, cx: &mut Context<Self>) -> bool {
        if let Some(UndoAction::HighlightsRestore { item_id, .. }) = self.undo_stack.last()
            && !self.highlight_restore_matches_current(item_id)
        {
            return false;
        }
        let Some(action) = self.undo_stack.pop() else {
            return false;
        };
        let count = match &action {
            UndoAction::Trash { ids } => ids.len(),
            UndoAction::Status { entries } => entries.len(),
            UndoAction::HighlightsRestore { .. } => 1,
        };
        self.apply_undo_action(action, cx);
        self.show_notice(crate::i18n::tf("已恢复 {count} 项", &[("count", format!("{}", count))]));
        cx.notify();
        true
    }

    fn apply_undo_action(&mut self, action: UndoAction, cx: &mut Context<Self>) {
        match action {
            UndoAction::Trash { ids } => {
                self.presentation.card_exit.cancel(&ids);
                self.presentation.deferred_query = None;
                self.bg.send(Job::Restore(ids));
            }
            UndoAction::HighlightsRestore {
                item_id,
                highlights,
            } => {
                let _ = self.apply_highlight_restore(item_id, highlights, cx);
            }
            UndoAction::Status { entries } => {
                let restored_ids: Vec<ItemId> =
                    entries.iter().map(|(id, _)| id.clone()).collect();
                self.presentation.card_exit.cancel(&restored_ids);
                self.presentation.deferred_query = None;
                let mut groups: Vec<(ItemStatus, Vec<ItemId>)> = Vec::new();
                for (id, status) in entries {
                    if let Some((_, ids)) = groups.iter_mut().find(|(s, _)| *s == status) {
                        ids.push(id);
                    } else {
                        groups.push((status, vec![id]));
                    }
                }
                for (status, mut ids) in groups {
                    let patch = Patch {
                        status: Some(status),
                        ..Default::default()
                    };
                    if ids.len() == 1 {
                        // 单条撤销走 Patch：后台回包会同步 clip_reader.item，顶栏归档图标立即复原。
                        self.bg.send(Job::Patch {
                            id: ids.remove(0),
                            patch,
                        });
                    } else {
                        self.bg.send(Job::PatchMany { ids, patch });
                    }
                }
            }
        }
        self.request_query(true);
        self.refresh_stats();
        cx.notify();
    }

}
