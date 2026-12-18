//! 媒体标注撤销入口的共享状态机：Toast 与键盘共用预检/出栈/反馈绑定与延迟确认。

use web_time::Instant;

use crate::state::media_notes::{MediaNoteTarget, MediaNotesState};
use crate::state::media_notes_queue::{
    MediaNotesJobOp, PendingRecovery, RestoreFeedback,
};
use crate::state::models::UndoAction;
use crate::ui::notifications::NoticeCenter;
use crate::*;

/// 一次撤销入口调用的裁决：非媒体动作交还通用撤销流程，失败保留下方可重试状态。
pub(crate) enum MediaUndoClaim {
    NotMedia,
    Handled,
    Denied(String),
    Claimed {
        action: UndoAction,
        feedback: RestoreFeedback,
    },
}

pub(crate) fn media_undo_precheck_with_state(
    action: &UndoAction,
    state: &MediaNotesState,
    library_open: bool,
) -> std::result::Result<(), String> {
    if state.library_switch_in_flight {
        return Err(crate::i18n::t("正在切换储存库，无法撤销该标注").to_string());
    }
    crate::app::media_notes_persist::media_notes_undo_precheck(
        action,
        state.library_generation,
        library_open,
    )
}

/// Toast「撤销」真实入口：只处理当前 Toast 绑定/栈顶的媒体标注动作。
pub(crate) fn claim_media_undo_from_toast(
    state: &mut MediaNotesState,
    stack: &mut Vec<UndoAction>,
    notices: &mut NoticeCenter,
    library_open: bool,
    now: Instant,
) -> MediaUndoClaim {
    let Some(toast_id) = notices.current_undo_toast_id(now) else {
        let pending = notices
            .toast
            .as_ref()
            .is_some_and(|toast| toast.kind == crate::ui::notifications::ToastKind::Undo && toast.undo_pending);
        return if pending {
            MediaUndoClaim::Handled
        } else {
            MediaUndoClaim::NotMedia
        };
    };
    let bound = state.toast_undo_action(toast_id);
    let had_binding = state
        .toast_undo
        .as_ref()
        .is_some_and(|binding| binding.toast_id == toast_id);
    let action = match bound {
        Some(action @ UndoAction::MediaNotesRestore { .. }) => action,
        Some(_) => return MediaUndoClaim::NotMedia,
        None => match stack.last() {
            Some(action @ UndoAction::MediaNotesRestore { .. }) => action.clone(),
            _ => return MediaUndoClaim::NotMedia,
        },
    };
    let pos = if had_binding {
        match stack.iter().position(|candidate| candidate == &action) {
            Some(pos) => pos,
            None => {
                state.clear_toast_undo_if(toast_id);
                return MediaUndoClaim::Handled;
            }
        }
    } else {
        stack.len() - 1
    };
    if let Err(reason) = media_undo_precheck_with_state(&action, state, library_open) {
        return MediaUndoClaim::Denied(reason);
    }
    if !notices.begin_undo_pending(toast_id, now) {
        return MediaUndoClaim::Handled;
    }
    stack.remove(pos);
    MediaUndoClaim::Claimed {
        action,
        feedback: RestoreFeedback::Toast {
            toast_id,
            restore_index: pos,
        },
    }
}

/// Cmd/Ctrl+Z 真实入口：仅当栈顶为媒体标注撤销时接管，不提前报成功。
pub(crate) fn claim_media_undo_from_keyboard(
    state: &mut MediaNotesState,
    stack: &mut Vec<UndoAction>,
    notices: &mut NoticeCenter,
    library_open: bool,
    now: Instant,
) -> MediaUndoClaim {
    let Some(action @ UndoAction::MediaNotesRestore { .. }) = stack.last() else {
        return MediaUndoClaim::NotMedia;
    };
    let action = action.clone();
    if let Err(reason) = media_undo_precheck_with_state(&action, state, library_open) {
        return MediaUndoClaim::Denied(reason);
    }
    let matching_toast = notices.current_undo_toast_id(now).filter(|toast_id| {
        match state.toast_undo.as_ref() {
            Some(binding) => binding.toast_id == *toast_id && binding.action == action,
            None => true,
        }
    });
    let restore_index = stack.len() - 1;
    let feedback = match matching_toast {
        Some(toast_id) if notices.begin_undo_pending(toast_id, now) => {
            RestoreFeedback::Toast {
                toast_id,
                restore_index,
            }
        }
        _ => RestoreFeedback::Keyboard { restore_index },
    };
    stack.pop();
    MediaUndoClaim::Claimed { action, feedback }
}

/// 以权威校验状态实际入队恢复；返回 `(request_id, 是否应立即派发队首)`。
pub(crate) fn enqueue_media_restore_action(
    state: &mut MediaNotesState,
    action: UndoAction,
    feedback: RestoreFeedback,
    library_open: bool,
) -> std::result::Result<(u64, bool), String> {
    let UndoAction::MediaNotesRestore {
        item_id,
        target,
        image_note,
        video_note,
        ..
    } = action.clone()
    else {
        return Err(crate::i18n::t("当前状态无法撤销该标注，请稍后重试").to_string());
    };
    media_undo_precheck_with_state(&action, state, library_open)?;
    let key_target = target.clone();
    let op = MediaNotesJobOp::Restore {
        target,
        image_note,
        video_note,
    };
    let recovery = PendingRecovery::Restore { action };
    Ok(state.enqueue_media_op_with_feedback(
        item_id,
        key_target,
        op,
        recovery,
        feedback,
    ))
}

/// 恢复真正落盘成功后确认对应 Toast 或键盘状态提示；绝不误改后来通知。
pub(crate) fn confirm_restore_feedback(
    state: &mut MediaNotesState,
    notices: &mut NoticeCenter,
    feedback: &RestoreFeedback,
    now: Instant,
) {
    match feedback {
        RestoreFeedback::Toast { toast_id, .. } => {
            notices.resolve_undo_for(*toast_id, crate::i18n::t("已恢复"), now);
            state.clear_toast_undo_if(*toast_id);
        }
        RestoreFeedback::Keyboard { .. } => {
            notices.show_restore_status_if_safe(
                crate::i18n::tf("已恢复 {count} 项", &[("count", "1".into())]),
                now,
            );
        }
        RestoreFeedback::None => {}
    }
}

/// 恢复失败：保留可点击 Toast 与撤销栈可重试性，不显示“已恢复”。
pub(crate) fn fail_restore_feedback(
    state: &mut MediaNotesState,
    notices: &mut NoticeCenter,
    feedback: &RestoreFeedback,
    now: Instant,
) {
    if let RestoreFeedback::Toast { toast_id, .. } = feedback {
        if !notices.fail_undo(
            *toast_id,
            crate::i18n::t("恢复失败，可点击重试"),
            now,
        ) {
            state.clear_toast_undo_if(*toast_id);
        }
    }
}

/// 失败撤销项回到原栈位置，避免压在后来动作之上破坏 Toast/键盘的 LIFO 归属。
pub(crate) fn restore_action_at(stack: &mut Vec<UndoAction>, action: UndoAction, feedback: &RestoreFeedback) {
    let index = match feedback {
        RestoreFeedback::Toast { restore_index, .. }
        | RestoreFeedback::Keyboard { restore_index } => Some(*restore_index),
        RestoreFeedback::None => None,
    };
    match index {
        Some(index) if index <= stack.len() => stack.insert(index, action),
        _ => stack.push(action),
    }
}

/// 把权威删除动作压栈并与新 Toast 绑定（只用于后台确认删除成功后）。
pub(crate) fn push_delete_undo_with_toast(
    state: &mut MediaNotesState,
    stack: &mut Vec<UndoAction>,
    notices: &mut NoticeCenter,
    undo: UndoAction,
    message: String,
    now: Instant,
) -> u64 {
    stack.push(undo.clone());
    if stack.len() > crate::state::models::UNDO_STACK_MAX {
        let overflow = stack.len() - crate::state::models::UNDO_STACK_MAX;
        stack.drain(0..overflow);
    }
    let toast_id = notices.push_undo(message, now);
    state.bind_toast_undo(toast_id, undo);
    toast_id
}

impl AppView {
    /// 将已通过入口校验的撤销动作按反馈绑定实际入队；失败回滚栈顶并提示。
    pub(crate) fn enqueue_claimed_media_undo(
        &mut self,
        action: UndoAction,
        feedback: RestoreFeedback,
        cx: &mut Context<Self>,
    ) -> bool {
        let library_open = self.lib.is_some();
        match enqueue_media_restore_action(&mut self.media_notes, action.clone(), feedback.clone(), library_open) {
            Ok((_, start_now)) => {
                if start_now {
                    self.dispatch_next_media_note_op();
                }
                cx.notify();
                true
            }
            Err(reason) => {
                let now = Instant::now();
                if let UndoAction::MediaNotesRestore { library_generation, .. } = &action
                    && *library_generation == self.media_notes.library_generation
                {
                    restore_action_at(&mut self.undo_stack, action, &feedback);
                }
                fail_restore_feedback(&mut self.media_notes, &mut self.notices, &feedback, now);
                self.notify_important(
                    "media-note-restore",
                    crate::i18n::t("标注未恢复"),
                    reason,
                    true,
                    None,
                );
                cx.notify();
                false
            }
        }
    }
}
