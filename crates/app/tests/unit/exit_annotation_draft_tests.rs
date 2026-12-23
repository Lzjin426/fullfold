//! 阅读器未提交批注草稿退出保护回归：纳入 blockers、默认返回保存、确认放弃才放行。

use std::path::Path;

use super::{
    ExitBlockers, ExitController, ExitDecision, ExitDraftGuardKeyAction, ExitIntent, ExitTrigger,
    exit_draft_guard_key_action,
};
use crate::state::media_notes::MediaNotesState;
use crate::state::video::VideoState;
use crate::ui::reader_pane::annotations::drafts::AnnotationDraftStore;

fn base_blockers() -> ExitBlockers {
    ExitBlockers::from_states(&VideoState::default(), &MediaNotesState::new())
}

#[::core::prelude::v1::test]
fn annotation_drafts_block_exit_and_cancel_preserves_drafts() {
    let lib = Path::new("/example/lib");
    let mut store = AnnotationDraftStore::default();
    store.set(lib, "art_1", "hl_1", "未提交批注".into(), "已保存");
    // 空串草稿同样代表「清空已保存批注但尚未提交」，必须计入。
    store.set(lib, "art_2", "hl_2", "".into(), "旧批注");
    assert!(store.has_drafts());
    assert_eq!(store.draft_count(), 2);

    // 旧行为：只看视频/媒体标注状态时 blockers 为空，退出不被拦截。
    let legacy = base_blockers();
    assert!(!legacy.has_any(), "旧 exit_blockers 未包含批注草稿");

    let blockers = legacy.with_annotation_drafts(store.has_drafts());
    assert!(blockers.has_any());
    assert!(blockers.annotation_drafts);

    let mut exit = ExitController::new();
    let decision = exit.request(ExitIntent::CloseWindow, ExitTrigger::User, blockers);
    assert_eq!(
        decision,
        ExitDecision::ConfirmDiscardAnnotationDrafts {
            retry_intent: ExitIntent::CloseWindow
        }
    );
    assert!(exit.draft_guard_open());
    assert!(
        !exit.draft_guard_confirm_focused(),
        "确认层默认必须聚焦安全项「返回保存」"
    );
    // Esc / 默认回车都走「返回保存」，只有切换焦点后回车才触发放弃。
    assert_eq!(
        exit_draft_guard_key_action("escape", false, false, false),
        ExitDraftGuardKeyAction::ReturnToSave
    );
    assert_eq!(
        exit_draft_guard_key_action("enter", false, false, false),
        ExitDraftGuardKeyAction::ReturnToSave
    );
    assert_eq!(
        exit_draft_guard_key_action("tab", false, false, false),
        ExitDraftGuardKeyAction::ToggleFocus
    );

    // 取消/返回保存：草稿原样保留，不留下重试卡。
    assert_eq!(exit.cancel_draft_guard(), Some(ExitIntent::CloseWindow));
    assert!(!exit.draft_guard_open());
    assert!(exit.retry_intent().is_none());
    assert!(store.has_drafts());
    assert_eq!(store.get(lib, "art_1", "hl_1"), Some("未提交批注"));
    assert_eq!(store.get(lib, "art_2", "hl_2"), Some(""));
}

#[::core::prelude::v1::test]
fn confirm_discard_clears_drafts_and_allows_exit() {
    let lib = Path::new("/example/lib");
    let mut store = AnnotationDraftStore::default();
    store.set(lib, "art_1", "hl_1", "草稿".into(), "已保存");
    let blockers = base_blockers().with_annotation_drafts(store.has_drafts());

    let mut exit = ExitController::new();
    assert_eq!(
        exit.request(ExitIntent::QuitApp, ExitTrigger::User, blockers),
        ExitDecision::ConfirmDiscardAnnotationDrafts {
            retry_intent: ExitIntent::QuitApp
        }
    );
    exit.toggle_draft_guard_confirm_focus();
    assert!(exit.draft_guard_confirm_focused());
    assert_eq!(
        exit_draft_guard_key_action("enter", false, false, exit.draft_guard_confirm_focused()),
        ExitDraftGuardKeyAction::DiscardAndExit
    );
    // 只有用户明确确认放弃才拿回退出意图并清空草稿。
    assert_eq!(exit.take_draft_guard_discard(), Some(ExitIntent::QuitApp));
    assert!(!exit.draft_guard_open());
    assert_eq!(store.clear_all(), 1);
    assert!(!store.has_drafts());

    let after = base_blockers().with_annotation_drafts(store.has_drafts());
    assert!(!after.has_any());
    assert_eq!(
        exit.request(ExitIntent::QuitApp, ExitTrigger::User, after),
        ExitDecision::AllowNow
    );
}

#[::core::prelude::v1::test]
fn recheck_after_downloads_finished_still_opens_draft_guard() {
    let mut exit = ExitController::new();
    let waiting = ExitBlockers {
        downloads_need_guard: true,
        ..ExitBlockers::default()
    };
    let decision = exit.request(ExitIntent::QuitApp, ExitTrigger::User, waiting);
    assert!(matches!(decision, ExitDecision::Wait { .. }));
    // 下载清理完成后发现批注草稿：停止退出等待并进入确认层，不静默放行。
    let with_drafts = ExitBlockers {
        annotation_drafts: true,
        ..ExitBlockers::default()
    };
    let progress = exit.recheck(with_drafts, false);
    assert!(matches!(
        progress,
        super::ExitProgress::ConfirmDiscardAnnotationDrafts(_)
    ));
    assert!(exit.draft_guard_open());
    assert!(!exit.draft_guard_confirm_focused());
    assert_eq!(exit.retry_intent(), Some(ExitIntent::QuitApp));
}
