//! 撤销/重做落盘：顶部 Toast 撤销与 Cmd/Ctrl+Z 共用。

use crate::*;
use std::path::{Path, PathBuf};

/// 撤回新建文件夹回包是否属于当前在飞条目（防重叠/迟到误判）。
pub(crate) fn folder_undo_reply_matches(
    pending: Option<&(String, String, PathBuf)>,
    id: &str,
    library_root: &Path,
) -> bool {
    pending.is_some_and(|(pid, _, proot)| pid == id && proot == library_root)
}

/// 清空回收站/彻底删除成功后，只剔除实际被删目标对应的撤销数据：
/// 同一条多目标动作中仍存活的条目、无关的 Status/TagsRestore、文件夹与外部标签动作全部保留。
pub(crate) fn prune_undo_stack_for_deleted_ids(stack: &mut Vec<UndoAction>, deleted: &[ItemId]) {
    let is_deleted = |id: &str| deleted.iter().any(|d| d == id);
    stack.retain_mut(|action| match action {
        UndoAction::Trash { ids } => {
            ids.retain(|id| !is_deleted(id));
            !ids.is_empty()
        }
        UndoAction::Status { entries } => {
            entries.retain(|(id, _)| !is_deleted(id));
            !entries.is_empty()
        }
        UndoAction::MediaNotesRestore { item_id, .. } => !is_deleted(item_id),
        UndoAction::TagsRestore { entries, .. } => {
            entries.retain(|(id, _, _)| !is_deleted(id));
            !entries.is_empty()
        }
        UndoAction::CreatedFolder { .. } | UndoAction::ExternalTagsRestore { .. } => true,
    });
}

/// 清空回收站成功：只按后台回包的真实已删 ID 裁剪，绝不误删无关 Status/TagsRestore。
pub(crate) fn prune_undo_stack_after_empty_trash(stack: &mut Vec<UndoAction>, deleted: &[ItemId]) {
    prune_undo_stack_for_deleted_ids(stack, deleted);
}

/// 彻底删除成功后只剔除被删条目：同一撤销动作中仍存活的条目保留，空动作移除。
pub(crate) fn prune_undo_stack_for_purge(stack: &mut Vec<UndoAction>, purged: &[ItemId]) {
    prune_undo_stack_for_deleted_ids(stack, purged);
}

/// 普通保存批次在飞时不阻塞用户撤回上一条动作；只有真正的撤回批次/文件夹/媒体恢复在途才挡连点。
pub(crate) fn undo_in_flight_state(
    pending_folder: bool,
    pending_tag_batches: &[crate::ui::inspector::tag_batch::PendingTagBatch],
    external_undo: bool,
    media_restore: bool,
) -> bool {
    pending_folder
        || pending_tag_batches.iter().any(|p| p.is_undo)
        || external_undo
        || media_restore
}

/// 栈顶是外部标签撤回、但其普通标签批次仍在途：保留栈顶等待，不静默吞掉这次撤销。
pub(crate) fn undo_waits_for_external_tag_batch(
    action: Option<&UndoAction>,
    external_pending: bool,
) -> bool {
    external_pending && matches!(action, Some(UndoAction::ExternalTagsRestore { .. }))
}

impl AppView {
    /// 是否有异步撤回仍在途（文件夹/内部标签/外部标签/媒体标注恢复），防止连点再次弹出撤销栈下一项。
    fn undo_in_flight(&self) -> bool {
        undo_in_flight_state(
            self.navigation.pending_folder_undo.is_some(),
            &self.navigation.pending_tag_batch,
            self.quiet.external_tags.pending_edit && self.quiet.external_tags.batch_is_undo,
            self.media_notes.has_pending_restore(),
        ) || self.modal.has_pending_restore()
    }

    /// Toast 上的「撤销」：回滚最近一步删除或状态变更。
    pub fn undo_from_toast(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        // 阅读器删除标注的 Toast 绑定当前文章与本地历史步骤：绝不改取全局栈顶。
        if let Some(toast) = self.notices.toast.as_ref()
            && toast.kind == crate::ui::notifications::ToastKind::Undo
            && let Some(crate::ui::notifications::ToastUndoBinding::Annotation { item_id, step_id }) =
                toast.undo_binding.clone()
        {
            let toast_id = toast.id;
            if toast.is_expired(now) || toast.undo_pending {
                return;
            }
            if !self.highlight_restore_matches_current(&item_id) {
                self.show_notice(crate::i18n::t("已切换到其他文章，无法撤销该标注").into());
                cx.notify();
                return;
            }
            let step_matches = self
                .clip_reader
                .as_ref()
                .and_then(|clip| clip.hl_history.top_undo_step())
                == Some(step_id);
            if !step_matches {
                return;
            }
            if self.undo_highlight_change_silent(cx) {
                self.notices.resolve_undo_for(
                    toast_id,
                    crate::i18n::t("已恢复"),
                    Instant::now(),
                );
            }
            cx.notify();
            return;
        }
        if self.undo_in_flight() {
            self.interaction.import_hint = None;
            let _ = self.notices.show_status_unless_undo_pending(
                crate::i18n::t("正在撤回，请稍候").into(),
                Instant::now(),
            );
            cx.notify();
            return;
        }
        if undo_waits_for_external_tag_batch(
            self.undo_stack.last(),
            self.quiet.external_tags.pending_edit,
        ) {
            self.interaction.import_hint = None;
            self.show_notice(crate::i18n::t("正在修改标签，请稍候").into());
            cx.notify();
            return;
        }
        // 媒体标注撤销只认当前 Toast 绑定/栈顶动作，真正落盘成功后才显示“已恢复”。
        let library_open = self.lib.is_some();
        match crate::app::media_notes_undo::claim_media_undo_from_toast(
            &mut self.media_notes,
            &mut self.undo_stack,
            &mut self.notices,
            library_open,
            now,
        ) {
            crate::app::media_notes_undo::MediaUndoClaim::NotMedia => {}
            crate::app::media_notes_undo::MediaUndoClaim::Handled => {
                cx.notify();
                return;
            }
            crate::app::media_notes_undo::MediaUndoClaim::Denied(reason) => {
                self.notify_important(
                    "media-note-undo",
                    crate::i18n::t("标注未恢复"),
                    reason,
                    true,
                    None,
                );
                cx.notify();
                return;
            }
            crate::app::media_notes_undo::MediaUndoClaim::Claimed { action, feedback } => {
                self.enqueue_claimed_media_undo(action, feedback, cx);
                return;
            }
        }
        if let Some(UndoAction::CreatedFolder { library_root, .. }) = self.undo_stack.last()
            && self.lib.as_ref().map(|l| &l.root) != Some(library_root)
        {
            self.undo_stack.pop();
            self.show_notice(crate::i18n::t("已切换资料库，无法撤回该文件夹").into());
            cx.notify();
            return;
        }
        if let Some(UndoAction::TagsRestore { library_root, .. }) = self.undo_stack.last()
            && self.lib.as_ref().map(|l| &l.root) != Some(library_root)
        {
            self.undo_stack.pop();
            self.show_notice(crate::i18n::t("已切换资料库，无法撤销该标签修改").into());
            cx.notify();
            return;
        }
        let Some(action) = self.undo_stack.pop() else {
            return;
        };
        // 兜底：即便 Toast 刚好过期/被替换，媒体标注恢复也必须等待真实落盘确认。
        if matches!(action, UndoAction::MediaNotesRestore { .. }) {
            let restore_index = self.undo_stack.len();
            self.enqueue_claimed_media_undo(
                action,
                crate::state::media_notes_queue::RestoreFeedback::Keyboard { restore_index },
                cx,
            );
            return;
        }
        // 异步撤回需要等真实回包；立刻把可点撤销 Toast 换成进行态，避免重复点击误撤下一项。
        if matches!(
            &action,
            UndoAction::CreatedFolder { .. }
                | UndoAction::TagsRestore { .. }
                | UndoAction::ExternalTagsRestore { .. }
        ) {
            self.notices.push_status(crate::i18n::t("正在撤回…").into(), now);
        }
        if self.apply_undo_action(action, cx) {
            self.notices.resolve_undo(crate::i18n::t("已恢复"), now);
        }
        cx.notify();
    }

    /// Cmd/Ctrl+Z：多步撤销（删除 / 归档均可撤回）。返回是否消费了这次按键。
    pub fn undo_last_action(&mut self, cx: &mut Context<Self>) -> bool {
        // 只读外部视图禁止通过快捷键撤回主图库。
        if self.quiet_gallery_active() {
            return true;
        }
        if self.undo_in_flight() {
            self.interaction.import_hint = None;
            let _ = self.notices.show_status_unless_undo_pending(
                crate::i18n::t("正在撤回，请稍候").into(),
                Instant::now(),
            );
            cx.notify();
            return true;
        }
        if undo_waits_for_external_tag_batch(
            self.undo_stack.last(),
            self.quiet.external_tags.pending_edit,
        ) {
            self.interaction.import_hint = None;
            self.show_notice(crate::i18n::t("正在修改标签，请稍候").into());
            cx.notify();
            return true;
        }
        let now = Instant::now();
        let library_open = self.lib.is_some();
        match crate::app::media_notes_undo::claim_media_undo_from_keyboard(
            &mut self.media_notes,
            &mut self.undo_stack,
            &mut self.notices,
            library_open,
            now,
        ) {
            crate::app::media_notes_undo::MediaUndoClaim::NotMedia => {}
            crate::app::media_notes_undo::MediaUndoClaim::Handled => {
                cx.notify();
                return true;
            }
            crate::app::media_notes_undo::MediaUndoClaim::Denied(reason) => {
                self.notify_important(
                    "media-note-undo",
                    crate::i18n::t("标注未恢复"),
                    reason,
                    true,
                    None,
                );
                cx.notify();
                return true;
            }
            crate::app::media_notes_undo::MediaUndoClaim::Claimed { action, feedback } => {
                self.enqueue_claimed_media_undo(action, feedback, cx);
                return true;
            }
        }
        if let Some(UndoAction::CreatedFolder { library_root, .. }) = self.undo_stack.last()
            && self.lib.as_ref().map(|l| &l.root) != Some(library_root)
        {
            self.undo_stack.pop();
            self.show_notice(crate::i18n::t("已切换资料库，无法撤回该文件夹").into());
            cx.notify();
            return true;
        }
        if let Some(UndoAction::TagsRestore { library_root, .. }) = self.undo_stack.last()
            && self.lib.as_ref().map(|l| &l.root) != Some(library_root)
        {
            self.undo_stack.pop();
            self.show_notice(crate::i18n::t("已切换资料库，无法撤销该标签修改").into());
            cx.notify();
            return true;
        }
        let Some(action) = self.undo_stack.pop() else {
            return false;
        };
        let count = match &action {
            UndoAction::Trash { ids } => ids.len(),
            UndoAction::Status { entries } => entries.len(),
            UndoAction::MediaNotesRestore { .. } => 1,
            UndoAction::CreatedFolder { .. } => 1,
            UndoAction::TagsRestore { entries, .. } => entries.len(),
            UndoAction::ExternalTagsRestore { ops, .. } => ops.len(),
        };
        if self.apply_undo_action(action, cx) {
            self.interaction.import_hint = None;
            let _ = self.notices.show_status_unless_undo_pending(
                crate::i18n::tf("已恢复 {count} 项", &[("count", format!("{}", count))]),
                Instant::now(),
            );
        }
        cx.notify();
        true
    }

    /// 执行撤回动作；返回 `true` 表示同步/旧路径可立即提示已恢复，`false` 表示需等真实回包确认。
    fn apply_undo_action(&mut self, action: UndoAction, cx: &mut Context<Self>) -> bool {
        match action {
            UndoAction::Trash { ids } => {
                self.presentation.card_exit.cancel(&ids);
                self.presentation.deferred_query = None;
                let library_stamp = self
                    .lib
                    .as_ref()
                    .map(crate::bg::library_stamp)
                    .unwrap_or_default();
                let request_id = crate::bg::next_recapture_request_id();
                self.modal.begin_trash_op(crate::state::modal::PendingTrashOp {
                    library_stamp,
                    request_id,
                    ids: ids.clone(),
                    kind: crate::state::modal::TrashOpKind::Restore,
                });
                self.bg.send(Job::RestoreTracked { ids, request_id });
                cx.notify();
                return false;
            }
            UndoAction::MediaNotesRestore {
                library_generation,
                item_id,
                target,
                image_note,
                video_note,
            } => {
                if !self.apply_media_notes_restore(
                    library_generation,
                    item_id,
                    target,
                    image_note,
                    video_note,
                    cx,
                ) {
                    // 预检失败时保留可重试撤销（apply 只在入口已预检后调用，此处兜底）。
                    self.show_notice(
                        crate::i18n::t("当前状态无法撤销该标注，请稍后重试").to_string(),
                    );
                }
            }
            UndoAction::CreatedFolder {
                id,
                name,
                library_root,
            } => {
                if self.lib.as_ref().map(|l| &l.root) != Some(&library_root) {
                    self.show_notice(crate::i18n::t("已切换资料库，无法撤回该文件夹").into());
                    return false;
                }
                if self.navigation.pending_folder_undo.is_some() {
                    self.push_undo_action(UndoAction::CreatedFolder { id, name, library_root });
                    self.show_notice(crate::i18n::t("正在撤回新建文件夹，请稍候").into());
                    return false;
                }
                self.notices.remove_card("undo-folder-failed");
                self.navigation.pending_folder_undo = Some((id.clone(), name, library_root.clone()));
                self.bg.send(Job::DeleteEmptyFolder { id, library_root });
                return false;
            }
            UndoAction::TagsRestore {
                library_root,
                entries,
            } => {
                if self.lib.as_ref().map(|l| &l.root) != Some(&library_root) {
                    self.show_notice(crate::i18n::t("已切换资料库，无法撤销该标签修改").into());
                    return false;
                }
                let inverted: Vec<(ItemId, Vec<String>, Vec<String>)> = entries
                    .into_iter()
                    .map(|(id, added, removed)| (id, removed, added))
                    .collect();
                self.dispatch_tag_batch_with_kind(inverted, true, cx);
                return false;
            }
            UndoAction::ExternalTagsRestore {
                library_root,
                key,
                ops,
            } => {
                if self.lib.as_ref().map(|l| &l.root) != Some(&library_root) {
                    self.show_notice(crate::i18n::t("已切换资料库，无法撤销该标签修改").into());
                    return false;
                }
                if self.quiet.external_tags.current_key.as_ref() != Some(&key) {
                    self.show_notice(crate::i18n::t("已切换图片，无法撤销该外部标签").into());
                    return false;
                }
                let inverted: Vec<(String, bool)> = ops.into_iter().rev().map(|(t, r)| (t, !r)).collect();
                self.start_quiet_external_tag_batch(inverted, true, cx);
                return false;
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
        true
    }

    /// 撤回新建文件夹回包：仅匹配当前在飞条目；成功清卡提示，失败压回撤销栈并给出可重试动作。
    pub(crate) fn handle_folder_undo_done(
        &mut self,
        id: FolderId,
        library_root: PathBuf,
        result: std::result::Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        if !folder_undo_reply_matches(
            self.navigation.pending_folder_undo.as_ref(),
            &id,
            &library_root,
        ) {
            cx.notify();
            return;
        }
        let Some((_, name, _)) = self.navigation.pending_folder_undo.take() else {
            return;
        };
        match result {
            Ok(()) => {
                self.notices.remove_card("undo-folder-failed");
                self.notices.resolve_undo(
                    crate::i18n::t("已撤回新建文件夹"),
                    web_time::Instant::now(),
                );
                self.show_notice(crate::i18n::t("已撤回新建文件夹").into());
                self.refresh_stats();
                self.request_query(false);
            }
            Err(msg) => {
                // 失败项只保留通知卡「重试」，绝不压回键盘可消费的撤销栈顶。
                let action = crate::app::keyboard_scope::folder_undo_failed(
                    &mut self.undo_stack,
                    id,
                    name,
                    library_root,
                );
                self.notify_important(
                    "undo-folder-failed",
                    crate::i18n::t("无法撤回新建文件夹"),
                    msg,
                    true,
                    Some(action),
                );
            }
        }
        cx.notify();
    }

    /// 通知卡「重试撤回文件夹」：同库、无在飞任务时重新派发，避免与 Cmd+Z 重复条目并存。
    pub(crate) fn retry_folder_undo(
        &mut self,
        id: FolderId,
        name: String,
        library_root: PathBuf,
        cx: &mut Context<Self>,
    ) {
        if self.lib.as_ref().map(|l| &l.root) != Some(&library_root) {
            self.show_notice(crate::i18n::t("已切换资料库，无法撤回该文件夹").into());
            cx.notify();
            return;
        }
        if self.navigation.pending_folder_undo.is_some() {
            self.show_notice(crate::i18n::t("正在撤回新建文件夹，请稍候").into());
            cx.notify();
            return;
        }
        self.undo_stack.retain(|a| {
            !matches!(a, UndoAction::CreatedFolder { id: aid, .. } if aid == &id)
        });
        self.notices.remove_card("undo-folder-failed");
        self.navigation.pending_folder_undo = Some((id.clone(), name, library_root.clone()));
        self.bg.send(Job::DeleteEmptyFolder { id, library_root });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::inspector::tag_batch::{FailedExternalTagBatch, FailedTagBatch};

    fn media_restore(item_id: &str) -> UndoAction {
        UndoAction::MediaNotesRestore {
            library_generation: 1,
            item_id: item_id.into(),
            target: crate::state::media_notes::MediaNoteTarget::image(item_id),
            image_note: None,
            video_note: None,
        }
    }

    #[::core::prelude::v1::test]
    fn folder_undo_reply_requires_same_pending_id_and_library() {
        let root = PathBuf::from("/lib/a");
        let pending = ("fld_1".to_string(), "New".to_string(), root.clone());
        assert!(folder_undo_reply_matches(Some(&pending), "fld_1", Path::new("/lib/a")));
        assert!(!folder_undo_reply_matches(None, "fld_1", Path::new("/lib/a")));
        assert!(!folder_undo_reply_matches(Some(&pending), "fld_2", Path::new("/lib/a")));
        assert!(!folder_undo_reply_matches(Some(&pending), "fld_1", Path::new("/lib/b")));
    }

    #[::core::prelude::v1::test]
    fn purge_prune_keeps_surviving_ids_and_other_actions() {
        let mut stack = vec![
            UndoAction::Trash { ids: vec!["a".into(), "b".into()] },
            UndoAction::Trash { ids: vec!["c".into()] },
            UndoAction::Status {
                entries: vec![("a".into(), ItemStatus::Inbox), ("b".into(), ItemStatus::Filed)],
            },
            UndoAction::TagsRestore {
                library_root: PathBuf::from("/lib/a"),
                entries: vec![("a".into(), vec![], vec![]), ("b".into(), vec![], vec![])],
            },
            media_restore("a"),
            media_restore("b"),
        ];
        prune_undo_stack_for_purge(&mut stack, &["a".into(), "c".into()]);
        assert_eq!(stack.len(), 4);
        assert!(matches!(&stack[0], UndoAction::Trash { ids } if ids == &vec!["b".to_string()]));
        assert!(matches!(&stack[1], UndoAction::Status { entries } if entries.len() == 1 && entries[0].0 == "b"));
        assert!(matches!(&stack[2], UndoAction::TagsRestore { entries, .. } if entries.len() == 1 && entries[0].0 == "b"));
        assert!(matches!(&stack[3], UndoAction::MediaNotesRestore { item_id, .. } if item_id == "b"));
    }

    #[::core::prelude::v1::test]
    fn empty_trash_prune_trims_only_actually_deleted_media_restore_and_keeps_unrelated() {
        let mut stack = vec![
            UndoAction::Trash { ids: vec!["gone".into(), "alive".into()] },
            UndoAction::Status {
                entries: vec![("gone".into(), ItemStatus::Inbox), ("other".into(), ItemStatus::Filed)],
            },
            media_restore("gone"),
            media_restore("other"),
            UndoAction::TagsRestore {
                library_root: PathBuf::from("/lib/a"),
                entries: vec![
                    ("gone".into(), vec!["x".into()], vec![]),
                    ("other".into(), vec![], vec!["y".into()]),
                ],
            },
            UndoAction::CreatedFolder {
                id: "f".into(), name: "F".into(), library_root: PathBuf::from("/lib/a"),
            },
            UndoAction::ExternalTagsRestore {
                library_root: PathBuf::from("/lib/a"),
                key: crate::state::quiet_external_tags::ExternalTagKey {
                    source_id: "fes_x".into(), rel: "a.png".into(),
                },
                ops: vec![("x".into(), true)],
            },
        ];
        prune_undo_stack_after_empty_trash(&mut stack, &["gone".into()]);
        assert_eq!(stack.len(), 6);
        assert!(matches!(&stack[0], UndoAction::Trash { ids } if ids == &vec!["alive".to_string()]));
        assert!(matches!(&stack[1], UndoAction::Status { entries } if entries.len() == 1 && entries[0].0 == "other"));
        assert!(matches!(&stack[2], UndoAction::MediaNotesRestore { item_id, .. } if item_id == "other"));
        assert!(matches!(&stack[3], UndoAction::TagsRestore { entries, .. } if entries.len() == 1 && entries[0].0 == "other"));
        assert!(matches!(&stack[4], UndoAction::CreatedFolder { .. }));
        assert!(matches!(&stack[5], UndoAction::ExternalTagsRestore { .. }));
    }

    #[::core::prelude::v1::test]
    fn prune_with_no_actual_deleted_ids_keeps_all_actions_intact() {
        let mut stack = vec![
            UndoAction::Trash { ids: vec!["a".into()] },
            UndoAction::Status { entries: vec![("a".into(), ItemStatus::Filed)] },
            media_restore("a"),
            UndoAction::CreatedFolder {
                id: "f".into(), name: "F".into(), library_root: PathBuf::from("/lib/a"),
            },
        ];
        prune_undo_stack_for_deleted_ids(&mut stack, &[]);
        assert_eq!(stack.len(), 4, "失败或空删除集合不得裁剪任何撤销动作");
        prune_undo_stack_for_deleted_ids(&mut stack, &["ghost".into()]);
        assert_eq!(stack.len(), 4, "未实际删除的 ID 不得误清无关动作");
    }

    #[::core::prelude::v1::test]
    fn undo_in_flight_ignores_ordinary_tag_batches_and_counts_media_restore() {
        let normal = crate::ui::inspector::tag_batch::PendingTagBatch {
            batch_id: 1, library_root: PathBuf::from("/lib/a"), is_undo: false,
        };
        assert!(!undo_in_flight_state(false, &[normal.clone()], false, false));
        let undo = crate::ui::inspector::tag_batch::PendingTagBatch {
            batch_id: 2, library_root: PathBuf::from("/lib/a"), is_undo: true,
        };
        assert!(undo_in_flight_state(false, &[normal, undo], false, false));
        assert!(undo_in_flight_state(true, &[], false, false));
        assert!(undo_in_flight_state(false, &[], true, false));
        assert!(undo_in_flight_state(false, &[], false, true));
        let key = crate::state::quiet_external_tags::ExternalTagKey { source_id: "src".into(), rel: "a.png".into() };
        let mut ext = vec![UndoAction::ExternalTagsRestore { library_root: PathBuf::from("/lib/a"), key, ops: vec![] }];
        assert!(undo_waits_for_external_tag_batch(ext.last(), true));
        assert!(!undo_waits_for_external_tag_batch(ext.last(), false));
        ext.clear();
        assert!(!undo_waits_for_external_tag_batch(ext.last(), true));
    }

    #[::core::prelude::v1::test]
    fn failure_queues_are_independent_and_external_queue_retryable() {
        let root_a = PathBuf::from("/lib/a");
        let root_b = PathBuf::from("/lib/b");
        let mut internal = Vec::<FailedTagBatch>::new();
        for (root, id, entry) in [
            (root_a.clone(), 1u64, "a"),
            (root_a.clone(), 2u64, "b"),
            (root_b.clone(), 1u64, "c"),
        ] {
            crate::ui::inspector::tag_batch::upsert_failed_tag_batch(
                &mut internal,
                FailedTagBatch {
                    batch_id: id,
                    library_root: root,
                    is_undo: false,
                    entries: vec![(entry.into(), vec![], vec![], "err".into())],
                },
            );
        }
        assert_eq!(internal.len(), 3);
        assert_ne!(
            crate::ui::inspector::tag_batch::tag_batch_notice_key(&root_a, 1),
            crate::ui::inspector::tag_batch::tag_batch_notice_key(&root_a, 2)
        );
        assert_ne!(
            crate::ui::inspector::tag_batch::tag_batch_notice_key(&root_a, 1),
            crate::ui::inspector::tag_batch::tag_batch_notice_key(&root_b, 1)
        );
        let taken = crate::ui::inspector::tag_batch::take_failed_tag_batch(&mut internal, &root_a, 1)
            .expect("batch 1 must exist");
        assert_eq!(taken.entries[0].0, "a");
        // 只消费指定库+批次，另外两批原样保留。
        assert!(internal.iter().any(|f| f.batch_id == 2 && f.library_root == root_a));
        assert!(internal.iter().any(|f| f.batch_id == 1 && f.library_root == root_b));

        // 外部失败队列保留失败项与剩余操作；部分成功只撤回已完成项。
        let mut external = Vec::<FailedExternalTagBatch>::new();
        let mut remaining = std::collections::VecDeque::new();
        remaining.push_back(("bad".to_string(), false));
        remaining.push_back(("later".to_string(), false));
        let key = crate::state::quiet_external_tags::ExternalTagKey {
            source_id: "fes_a".into(),
            rel: "a.png".into(),
        };
        crate::ui::inspector::tag_batch::upsert_failed_external_tag_batch(
            &mut external,
            FailedExternalTagBatch {
                batch_id: 9,
                library_root: root_a.clone(),
                key: key.clone(),
                repo_id: "repo".into(),
                is_undo: false,
                remaining: remaining.clone(),
            },
        );
        let retried = crate::ui::inspector::tag_batch::take_failed_external_tag_batch(
            &mut external,
            &root_a,
            9,
        )
        .expect("external failure retained");
        assert_eq!(retried.remaining, remaining);
        assert_eq!(
            crate::ui::inspector::tag_batch::external_partial_undo_ops(&[("ok1".into(), false), ("ok2".into(), true)], false),
            Some(vec![("ok1".into(), false), ("ok2".into(), true)])
        );
        assert_eq!(
            crate::ui::inspector::tag_batch::external_partial_undo_ops(&[("ok".into(), false)], true),
            None
        );
        // 另一个库/批次不会误消费。
        assert!(crate::ui::inspector::tag_batch::take_failed_external_tag_batch(&mut external, &root_b, 9).is_none());
    }
}
