//! 媒体标注持久化操作链：串行队列、保存/删除/撤销、失败恢复与权威回填。
//!
//! 数据安全原则：不截断、不清空、不乐观显示未确认结果；每个请求绑定资料库代次、
//! 媒体目标与请求号；失败恢复完整草稿且绝不覆盖正在编辑的另一条草稿。

use crate::state::media_notes::*;
use crate::state::media_notes_queue::*;
use crate::ui::image_viewer::ViewerSurface;
use crate::*;
use fullfold_core::media_notes::normalized_video_id;
use fullfold_core::{ImageNote, VideoNote};

use super::media_notes::media_notes_now_ms;

/// 处理媒体标注回包所需的最小宿主能力；GPUI 真实入口与隔离临时库测试实现同一契约。
pub(crate) trait MediaNotesResponseHost {
    fn media_notes_state(&mut self) -> &mut MediaNotesState;
    fn media_notes_current_target(&self) -> Option<MediaNoteTarget>;
    fn media_notes_apply_response_field(
        &mut self,
        item_id: &str,
        target: &MediaNoteTarget,
        item: &Item,
    );
    fn media_notes_undo_stack(&mut self) -> &mut Vec<UndoAction>;
    fn media_notes_notify(&mut self, key: &str, title: String, body: String);
    fn media_notes_show_undo_notice(&mut self, msg: String);
    /// 删除成功后把权威撤销项压栈、显示绑定 Toast（默认实现兼容旧宿主）。
    fn media_notes_push_delete_undo(&mut self, undo: UndoAction, msg: String) {
        self.media_notes_undo_stack().push(undo);
        self.media_notes_show_undo_notice(msg);
    }
    /// 恢复真正落盘成功后的确认反馈（Toast/键盘）；由真实宿主实现。
    fn media_notes_restore_confirmed(&mut self, _feedback: &RestoreFeedback) {}
    /// 恢复失败后的 Toast 可重试恢复；由真实宿主实现。
    fn media_notes_restore_failed_feedback(&mut self, _feedback: &RestoreFeedback) {}
    fn media_notes_dispatch_next(&mut self);
}

struct AppMediaResponseHost<'a> {
    app: &'a mut AppView,
}

impl MediaNotesResponseHost for AppMediaResponseHost<'_> {
    fn media_notes_state(&mut self) -> &mut MediaNotesState {
        &mut self.app.media_notes
    }

    fn media_notes_current_target(&self) -> Option<MediaNoteTarget> {
        self.app.media_notes_current_target()
    }

    fn media_notes_apply_response_field(
        &mut self,
        item_id: &str,
        target: &MediaNoteTarget,
        item: &Item,
    ) {
        self.app.apply_response_field(item_id, target, item);
    }

    fn media_notes_undo_stack(&mut self) -> &mut Vec<UndoAction> {
        &mut self.app.undo_stack
    }

    fn media_notes_notify(&mut self, key: &str, title: String, body: String) {
        let clears_switch_wait = key == "media-note-switch";
        let body_for_welcome = body.clone();
        self.app.notify_important(key, title, body, true, None);
        if clears_switch_wait && let Some(welcome) = &mut self.app.welcome {
            welcome.busy = false;
            welcome.error = Some(body_for_welcome);
        }
    }

    fn media_notes_show_undo_notice(&mut self, msg: String) {
        self.app.show_undo_notice(msg);
    }

    fn media_notes_push_delete_undo(&mut self, undo: UndoAction, msg: String) {
        let now = web_time::Instant::now();
        self.app.interaction.import_hint = None;
        crate::app::media_notes_undo::push_delete_undo_with_toast(
            &mut self.app.media_notes,
            &mut self.app.undo_stack,
            &mut self.app.notices,
            undo,
            msg,
            now,
        );
    }

    fn media_notes_restore_confirmed(&mut self, feedback: &RestoreFeedback) {
        crate::app::media_notes_undo::confirm_restore_feedback(
            &mut self.app.media_notes,
            &mut self.app.notices,
            feedback,
            web_time::Instant::now(),
        );
    }

    fn media_notes_restore_failed_feedback(&mut self, feedback: &RestoreFeedback) {
        crate::app::media_notes_undo::fail_restore_feedback(
            &mut self.app.media_notes,
            &mut self.app.notices,
            feedback,
            web_time::Instant::now(),
        );
    }

    fn media_notes_dispatch_next(&mut self) {
        self.app.dispatch_next_media_note_op();
    }
}

/// 真实 `handle_media_notes_patched` 状态机（GPUI 入口与隔离测试共用）：
/// 仅接受当前库代次/目标/条目/队首请求号全部匹配的回包；成功应用所属媒体字段，
/// 失败恢复完整草稿/撤销项且绝不覆盖另一份活动草稿。
pub(crate) fn handle_media_notes_patched<H: MediaNotesResponseHost>(
    host: &mut H,
    id: ItemId,
    library_gen: u64,
    target: MediaNoteTarget,
    request_id: u64,
    result: std::result::Result<Item, String>,
) -> Option<(MediaNoteTarget, NoteDraft)> {
    let Some(pending) = host
        .media_notes_state()
        .take_media_op_response(library_gen, &id, &target, request_id)
    else {
        // 切库旧回包 / 非队首乱序 / 目标不符：静默忽略，不碰现有草稿与条目显示。
        return None;
    };
    let mut reopen_request: Option<(MediaNoteTarget, NoteDraft)> = None;
    let feedback = host
        .media_notes_state()
        .take_restore_feedback(pending.request_id);
    let failed = result.is_err();
    match result {
        Ok(item) => {
            host.media_notes_apply_response_field(&id, &pending.target, &item);
            match pending.recovery {
                PendingRecovery::Delete { .. } => {
                    // 必须使用后台实际删除前捕获的权威记录；绝不使用界面可能过期的旧副本。
                    let captured = host.media_notes_state().take_delete_capture(
                        pending.library_generation,
                        &pending.item_id,
                        &pending.target,
                        pending.request_id,
                    );
                    if let Some(Some(snapshot)) = captured {
                        let (image_note, video_note) = snapshot.into_parts();
                        let undo = UndoAction::MediaNotesRestore {
                            library_generation: pending.library_generation,
                            item_id: pending.item_id.clone(),
                            target: pending.target.clone(),
                            image_note,
                            video_note,
                        };
                        let note_id = match &undo {
                            UndoAction::MediaNotesRestore { image_note, video_note, .. } => {
                                image_note
                                    .as_ref()
                                    .map(|(_, n)| n.id.clone())
                                    .or_else(|| video_note.as_ref().map(|(_, n)| n.id.clone()))
                            }
                            _ => None,
                        };
                        if let Some(note_id) = note_id {
                            if host.media_notes_state().selected_note_id(&pending.target)
                                == Some(note_id.as_str())
                            {
                                host.media_notes_state().set_selected(&pending.target, None);
                            }
                        }
                        host.media_notes_push_delete_undo(
                            undo,
                            crate::i18n::t("已删除").to_string(),
                        );
                    }
                }
                PendingRecovery::Save { .. } => {
                    // 若此前同目标失败草稿因活动草稿冲突被暂存，本目标成功保存后重新放回草稿表。
                    let deferred = host
                        .media_notes_state()
                        .take_deferred_draft(&pending.target);
                    if let Some(draft) = deferred {
                        host.media_notes_state()
                            .recover_failed_draft(pending.target.clone(), draft);
                    }
                }
                PendingRecovery::Restore { .. } => {
                    host.media_notes_restore_confirmed(&feedback);
                }
            }
        }
        Err(error) => match pending.recovery {
            PendingRecovery::Save {
                draft,
                reopen_editor,
            } => {
                let outcome = host
                    .media_notes_state()
                    .recover_failed_draft(pending.target.clone(), draft);
                let can_reopen = matches!(
                    outcome,
                    RestoredDraftOutcome::Inserted | RestoredDraftOutcome::AlreadySame
                );
                if reopen_editor
                    && can_reopen
                    && host.media_notes_current_target().as_ref() == Some(&pending.target)
                    && host.media_notes_state().editor.is_none()
                {
                    if let Some(draft) = host
                        .media_notes_state()
                        .drafts
                        .get(&pending.target)
                        .cloned()
                    {
                        reopen_request = Some((pending.target.clone(), draft));
                    }
                }
                let body = if outcome == RestoredDraftOutcome::Deferred {
                    format!("{error}（当前编辑内容已保留，失败草稿另存待恢复）")
                } else {
                    error
                };
                host.media_notes_notify(
                    "media-note-save",
                    crate::i18n::t("标注未保存").to_string(),
                    body,
                );
            }
            PendingRecovery::Delete { restore_draft } => {
                if let Some((draft, reopen_editor)) = restore_draft {
                    let outcome = host
                        .media_notes_state()
                        .recover_failed_draft(pending.target.clone(), draft);
                    let can_reopen = matches!(
                        outcome,
                        RestoredDraftOutcome::Inserted | RestoredDraftOutcome::AlreadySame
                    );
                    if reopen_editor
                        && can_reopen
                        && host.media_notes_current_target().as_ref() == Some(&pending.target)
                        && host.media_notes_state().editor.is_none()
                    {
                        if let Some(draft) = host
                            .media_notes_state()
                            .drafts
                            .get(&pending.target)
                            .cloned()
                        {
                            reopen_request = Some((pending.target.clone(), draft));
                        }
                    }
                }
                host.media_notes_notify(
                    "media-note-delete",
                    crate::i18n::t("标注未删除").to_string(),
                    error,
                );
            }
            PendingRecovery::Restore { action } => {
                // 恢复失败时把撤销项放回栈顶，用户仍可重试；切库后旧项不复活。
                if let UndoAction::MediaNotesRestore {
                    library_generation, ..
                } = &action
                    && *library_generation == host.media_notes_state().library_generation
                {
                    let stack = host.media_notes_undo_stack();
                    crate::app::media_notes_undo::restore_action_at(stack, action, &feedback);
                }
                host.media_notes_restore_failed_feedback(&feedback);
                host.media_notes_notify(
                    "media-note-restore",
                    crate::i18n::t("标注未恢复").to_string(),
                    error,
                );
            }
        },
    }
    if failed {
        if host
            .media_notes_state()
            .cancel_deferred_library_switch_on_failure()
        {
            host.media_notes_notify(
                "media-note-switch",
                crate::i18n::t("已取消切换储存库").to_string(),
                crate::i18n::t("有标注未能保存，已留在当前储存库；草稿已保留，可重试后再切换。")
                    .to_string(),
            );
        }
    }
    host.media_notes_dispatch_next();
    reopen_request
}

/// 媒体标注撤销预检：库代次、当前库与目标/记录一致性全部通过才允许出栈落盘。
pub(crate) fn media_notes_undo_precheck(
    action: &UndoAction,
    library_generation: u64,
    library_open: bool,
) -> std::result::Result<(), String> {
    let UndoAction::MediaNotesRestore {
        library_generation: action_generation,
        item_id,
        target,
        image_note,
        video_note,
    } = action
    else {
        return Ok(());
    };
    if *action_generation != library_generation {
        return Err(crate::i18n::t("资料库已切换，无法撤销该标注").to_string());
    }
    if !library_open {
        return Err(crate::i18n::t("资料库尚未打开，无法撤销该标注").to_string());
    }
    if target.item_id() != item_id {
        return Err(crate::i18n::t("撤销目标与标注条目不一致，已保留可重试撤销").to_string());
    }
    let valid = match target {
        MediaNoteTarget::Image { .. } => {
            image_note.is_some()
                && video_note.is_none()
                && image_note
                    .as_ref()
                    .is_some_and(|(_, note)| !note.id.trim().is_empty())
        }
        MediaNoteTarget::Video { video_id, .. } => {
            video_note.is_some()
                && image_note.is_none()
                && video_note.as_ref().is_some_and(|(_, note)| {
                    !note.id.trim().is_empty()
                        && normalized_video_id(&note.video_id) == *video_id
                })
        }
    };
    if !valid {
        return Err(crate::i18n::t("撤销目标与记录不一致，已保留可重试撤销").to_string());
    }
    Ok(())
}

/// Toast 与 Cmd/Ctrl+Z 两个真实入口共用：仅当栈顶是媒体标注撤销时校验并出栈；
/// 校验失败原样保留栈顶（可重试），非媒体标注交由现有流程处理。
pub(crate) fn take_media_notes_undo_at_entry(
    stack: &mut Vec<UndoAction>,
    library_generation: u64,
    library_open: bool,
) -> std::result::Result<Option<UndoAction>, String> {
    let Some(action @ UndoAction::MediaNotesRestore { .. }) = stack.last() else {
        return Ok(None);
    };
    media_notes_undo_precheck(action, library_generation, library_open)?;
    Ok(stack.pop())
}

/// 顶部 Toast「撤销」真实入口使用的媒体标注校验/出栈规则（与 Cmd/Ctrl+Z 共用底层实现）。
pub(crate) fn undo_from_toast_media_gate(
    stack: &mut Vec<UndoAction>,
    library_generation: u64,
    library_open: bool,
) -> std::result::Result<Option<UndoAction>, String> {
    take_media_notes_undo_at_entry(stack, library_generation, library_open)
}

/// Cmd/Ctrl+Z 真实入口使用的媒体标注校验/出栈规则（校验失败保留栈顶可重试）。
pub(crate) fn undo_last_action_media_gate(
    stack: &mut Vec<UndoAction>,
    library_generation: u64,
    library_open: bool,
) -> std::result::Result<Option<UndoAction>, String> {
    take_media_notes_undo_at_entry(stack, library_generation, library_open)
}

impl AppView {
    /// 保存当前编辑框内容：先完整校验（不截断草稿），通过后关闭编辑框并串行入队。
    pub(crate) fn save_media_note_editor(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.media_notes.editor.as_ref().map(|e| e.target.clone()) else {
            return;
        };
        // 中文输入法组合态不提交半成品；草稿与输入框保持原样，等选词结束后再保存。
        if self
            .media_notes
            .editor
            .as_ref()
            .is_some_and(|editor| editor.input.read(cx).is_composing())
        {
            return;
        }
        self.sync_media_note_editor_text(cx);
        if self.media_notes.library_switch_in_flight {
            self.notify_important(
                "media-note-switch",
                crate::i18n::t("标注未保存"),
                crate::i18n::t("正在切换储存库，请稍候再保存标注").to_string(),
                true,
                None,
            );
            cx.notify();
            return;
        }
        let Some(draft) = self.media_notes.drafts.get(&target).cloned() else {
            return;
        };
        let Some(item) = self.media_notes_item(target.item_id()).cloned() else {
            self.notify_important(
                "media-note-save",
                crate::i18n::t("标注未保存"),
                crate::i18n::t("当前条目尚未加载完成，请稍后重试").to_string(),
                true,
                None,
            );
            return;
        };
        if let Some(issue) = draft_save_issue(&target, &draft, &item) {
            let (title, body) = match issue {
                MediaNotesDraftIssue::Empty => (
                    crate::i18n::t("标注未保存"),
                    crate::i18n::t("请先填写标注内容").to_string(),
                ),
                MediaNotesDraftIssue::TooLong { count } => (
                    crate::i18n::t("标注未保存"),
                    crate::i18n::tf(
                        "标注不能超过 {max} 字（当前 {count} 字），请删减后再保存",
                        &[
                            ("max", format!("{}", fullfold_core::media_notes::MEDIA_NOTE_MAX_CHARS)),
                            ("count", format!("{count}")),
                        ],
                    ),
                ),
                MediaNotesDraftIssue::TooMany { existing } => (
                    crate::i18n::t("标注未保存"),
                    crate::i18n::tf(
                        "最多保存 {max} 条标注（当前 {count} 条），请先删除不需要的标注",
                        &[
                            ("max", format!("{}", fullfold_core::media_notes::MEDIA_NOTES_MAX)),
                            ("count", format!("{existing}")),
                        ],
                    ),
                ),
                MediaNotesDraftIssue::MissingEdit => (
                    crate::i18n::t("标注未保存"),
                    crate::i18n::t("要编辑的标注已不存在，请复制内容后重新添加").to_string(),
                ),
            };
            self.notify_important("media-note-save", title, body, true, None);
            // 草稿与编辑框原封不动保留，用户可以继续删减/重试。
            cx.notify();
            return;
        }
        // 校验通过后才收起编辑框；失败由队列恢复同一份完整草稿。
        if self
            .media_notes
            .editor
            .as_ref()
            .is_some_and(|editor| editor.target == target)
        {
            self.media_notes.editor = None;
        }
        self.media_notes.remove_draft(&target);
        let item_id = target.item_id().to_string();
        let now = media_notes_now_ms();
        let recovery = PendingRecovery::Save {
            draft: draft.clone(),
            reopen_editor: true,
        };
        self.enqueue_media_note_op(
            item_id,
            target.clone(),
            MediaNotesJobOp::Save { target, draft, now },
            recovery,
        );
        cx.notify();
    }

    /// 删除一条标注：不先乐观删除，待后台确认成功后写入撤销栈并提示。
    pub(crate) fn delete_media_note(
        &mut self,
        target: MediaNoteTarget,
        note_id: String,
        cx: &mut Context<Self>,
    ) {
        if self.media_notes_current_target().as_ref() != Some(&target) {
            return;
        }
        if self.media_notes.library_switch_in_flight {
            self.notify_important(
                "media-note-switch",
                crate::i18n::t("标注未删除"),
                crate::i18n::t("正在切换储存库，请稍候再操作标注").to_string(),
                true,
                None,
            );
            cx.notify();
            return;
        }
        // 同一记录已有删除在途时忽略连点，避免重复入队/重复撤销项。
        if self.media_notes.pending_ops.iter().any(|pending| {
            matches!(
                &pending.op,
                MediaNotesJobOp::Delete { target: queued_target, note_id: queued_id }
                    if queued_target == &target && queued_id == &note_id
            )
        }) {
            return;
        }
        let Some(item) = self.media_notes_item(target.item_id()).cloned() else {
            return;
        };
        if !media_note_target_has_note(&target, &item, &note_id) {
            return;
        }
        let editing_deleted = self
            .media_notes
            .editor
            .as_ref()
            .is_some_and(|editor| editor.target == target)
            && self
                .media_notes
                .drafts
                .get(&target)
                .and_then(|draft| draft.edit_id.as_deref())
                == Some(note_id.as_str());
        let restore_draft = if editing_deleted {
            let draft = self.media_notes.remove_draft(&target);
            self.media_notes.editor = None;
            draft.map(|draft| (draft, true))
        } else {
            None
        };
        let item_id = target.item_id().to_string();
        // 删除成功后的撤销快照由后台在真正删除前从最新权威条目捕获，这里不再保存界面旧副本。
        let recovery = PendingRecovery::Delete { restore_draft };
        self.enqueue_media_note_op(
            item_id,
            target.clone(),
            MediaNotesJobOp::Delete {
                target,
                note_id,
            },
            recovery,
        );
        cx.notify();
    }

    /// 撤销删除的预检：库代次、目标与记录必须一致且当前有可用库；不通过时调用方保留栈顶。
    pub(crate) fn media_notes_undo_precheck(&self, action: &UndoAction) -> std::result::Result<(), String> {
        media_notes_undo_precheck(action, self.media_notes.library_generation, self.lib.is_some())
    }


    /// 撤销删除：按权威最新记录只恢复被删 ID（后台读取最新磁盘条目，不从空快照整写）。
    pub(crate) fn apply_media_notes_restore(
        &mut self,
        library_generation: u64,
        item_id: ItemId,
        target: MediaNoteTarget,
        image_note: Option<(usize, ImageNote)>,
        video_note: Option<(usize, VideoNote)>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.media_notes.library_switch_in_flight {
            return false;
        }
        let action = UndoAction::MediaNotesRestore {
            library_generation,
            item_id: item_id.clone(),
            target: target.clone(),
            image_note: image_note.clone(),
            video_note: video_note.clone(),
        };
        if self.media_notes_undo_precheck(&action).is_err() {
            return false;
        }
        let (_, start_now) = self.media_notes.enqueue_media_op_with_feedback(
            item_id,
            target.clone(),
            MediaNotesJobOp::Restore {
                target,
                image_note,
                video_note,
            },
            PendingRecovery::Restore { action },
            RestoreFeedback::None,
        );
        if start_now {
            self.dispatch_next_media_note_op();
        }
        cx.notify();
        true
    }

    fn enqueue_media_note_op(
        &mut self,
        item_id: ItemId,
        target: MediaNoteTarget,
        op: MediaNotesJobOp,
        recovery: PendingRecovery,
    ) -> u64 {
        let (request_id, start_now) = self
            .media_notes
            .enqueue_media_op(item_id, target, op, recovery);
        if start_now {
            self.dispatch_next_media_note_op();
        }
        request_id
    }

    /// 派发队首请求：同一时刻只发送一笔，后续等待回包后顺序执行；队列清空后放行延后的切库。
    pub(crate) fn dispatch_next_media_note_op(&mut self) {
        let Some(front) = self.media_notes.claim_front_media_op_for_dispatch() else {
            if !self.media_notes.has_pending_ops() {
                self.maybe_dispatch_deferred_library_switch();
            }
            return;
        };
        self.bg.send(Job::PatchMediaNotes {
            id: front.item_id,
            library_gen: front.library_generation,
            target: front.target,
            request_id: front.request_id,
            op: front.op,
        });
    }

    fn apply_response_field(
        &mut self,
        item_id: &str,
        target: &MediaNoteTarget,
        item: &Item,
    ) {
        match target {
            MediaNoteTarget::Image { .. } => {
                self.apply_media_notes_to_loaded_items(
                    item_id,
                    Some(item.image_notes.clone()),
                    None,
                );
            }
            MediaNoteTarget::Video { .. } => {
                self.apply_media_notes_to_loaded_items(
                    item_id,
                    None,
                    Some(item.video_notes.clone()),
                );
            }
        }
    }

    /// 真实回包入口：绑定当前 GPUI 上下文适配器，交给共享的 `handle_media_notes_patched`
    /// 状态机处理（同一函数被隔离测试直接驱动真实临时库）。
    pub(crate) fn handle_media_notes_patched(
        &mut self,
        id: ItemId,
        library_gen: u64,
        target: MediaNoteTarget,
        request_id: u64,
        result: std::result::Result<Item, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let matched_front = self.media_notes.library_generation == library_gen
            && self.media_notes.front_pending_op().is_some_and(|front| {
                front.library_generation == library_gen
                    && front.item_id == id
                    && front.target == target
                    && front.request_id == request_id
            });
        let failed = result.is_err();
        let mut host = AppMediaResponseHost { app: self };
        let reopen = handle_media_notes_patched(
            &mut host,
            id,
            library_gen,
            target,
            request_id,
            result,
        );
        if let Some((target, draft)) = reopen {
            self.open_draft_editor(target, draft, window, cx);
        }
        self.on_media_notes_response_for_exit(matched_front, failed, window, cx);
        cx.notify();
    }

    /// 画布右键：在图片上弹出「在此标注 / 查看标注」菜单。
    pub(crate) fn media_notes_canvas_right_click(
        &mut self,
        surface: ViewerSurface,
        pointer: (f32, f32),
        cx: &mut Context<Self>,
    ) -> bool {
        if surface != ViewerSurface::Overlay {
            return false;
        }
        let Some(target) = self.media_notes_image_target() else {
            return false;
        };
        let Some(vp) = self.viewer_viewport(ViewerSurface::Overlay) else {
            return false;
        };
        let scale = self.viewer_scale(ViewerSurface::Overlay, &vp);
        let pan = self.viewer_pan(ViewerSurface::Overlay);
        let image_rect = vp.image_rect(scale, pan);
        let Some((x, y)) = image_note_point(pointer, image_rect) else {
            return false;
        };
        let item_id = target.item_id().to_string();
        self.show_context_menu(ContextMenu {
            kind: ContextMenuKind::MediaImageNote { item_id, x, y },
            pos: point(px(pointer.0), px(pointer.1)),
        });
        cx.notify();
        true
    }

    /// 带窗口的画布左键标注入口（canvas.rs 的唯一调用点）。
    pub(crate) fn media_notes_canvas_left_down_with_window(
        &mut self,
        surface: ViewerSurface,
        pointer: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if surface != ViewerSurface::Overlay {
            return false;
        }
        let Some(target) = self.media_notes_image_target() else {
            if self.media_notes.editor.is_some() {
                self.close_media_note_editor_stash(cx);
                cx.notify();
            }
            return false;
        };
        let Some(vp) = self.viewer_viewport(ViewerSurface::Overlay) else {
            return false;
        };
        let scale = self.viewer_scale(ViewerSurface::Overlay, &vp);
        let pan = self.viewer_pan(ViewerSurface::Overlay);
        let image_rect = vp.image_rect(scale, pan);
        let point = image_note_point(pointer, image_rect);
        if self.media_notes.panel_open_for(&target) {
            if let Some((x, y)) = point {
                self.media_notes_open_image_new(target, x, y, window, cx);
                return true;
            }
        }
        if self.media_notes.editor.is_some() {
            self.close_media_note_editor_stash(cx);
            cx.notify();
        }
        false
    }
}
