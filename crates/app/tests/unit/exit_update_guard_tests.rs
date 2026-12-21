//! 切库在途 + 系统终止回复恰好一次、更新安装/重启退出门禁的定向状态回归。
//! 全部使用纯状态与注入替身，不启动桌面、不触发真实更新或退出。

use std::cell::Cell;
use std::path::PathBuf;

use super::{StagedUpdate, UpdateRestartFlow, UpdateRestartPhase};
use crate::app::exit_guard::{
    ExitBlockers, ExitController, ExitDecision, ExitGate, ExitIntent, ExitProgress,
    ExitTrigger, PendingExit,
};
use crate::app::media_notes_switch::{library_switch_open_failed, LibrarySwitchPlan};
use crate::state::media_notes::{MediaNotesState, MediaNoteTarget, NoteDraft};
use crate::state::media_notes_queue::{MediaNotesJobOp, PendingRecovery};
use crate::state::video::VideoState;

fn target() -> MediaNoteTarget {
    MediaNoteTarget::image("item_1")
}

fn draft_for(edit_id: Option<&str>, text: &str) -> NoteDraft {
    NoteDraft {
        edit_id: edit_id.map(str::to_string),
        x: 0.5,
        y: 0.5,
        at_ms: 0,
        text: text.to_string(),
        created_at: 1,
        updated_at: 1,
    }
}

fn queued_save_state(text: &str) -> (MediaNotesState, u64) {
    let mut state = MediaNotesState::new();
    state.reset_for_library();
    let target = target();
    let draft = draft_for(None, text);
    let (request_id, _) = state.enqueue_media_op(
        "item_1".into(),
        target.clone(),
        MediaNotesJobOp::Save {
            target,
            draft: draft.clone(),
            now: 1,
        },
        PendingRecovery::Save {
            draft,
            reopen_editor: true,
        },
    );
    (state, request_id)
}

fn take_front(state: &mut MediaNotesState) {
    let front = state.front_pending_op().expect("应有队首请求").clone();
    assert!(state
        .take_media_op_response(
            front.library_generation,
            &front.item_id,
            &front.target,
            front.request_id,
        )
        .is_some());
}

fn video_with_download() -> VideoState {
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;
    let mut video = VideoState::default();
    video.downloads.insert(
        ("item_1".into(), "v0".into()),
        crate::VideoDlUi {
            cancel: Arc::new(AtomicBool::new(false)),
            downloaded: 10,
            total: Some(100),
            speed_bps: Some(5),
            phase: "download",
            cancelling: false,
            auto_play: false,
        },
    );
    video
}

fn staged_update() -> StagedUpdate {
    StagedUpdate {
        version: "0.2.0".into(),
        path: PathBuf::from("C:/Users/alice/AppData/Local/Temp/Fullfold-v0.2.0-setup.exe"),
    }
}

#[derive(Default)]
struct FakeEffects {
    install_attempts: Cell<usize>,
    installs: Cell<usize>,
    relaunch_attempts: Cell<usize>,
    relaunches: Cell<usize>,
    quits: Cell<usize>,
    fail_install_once: Cell<bool>,
    fail_relaunch_once: Cell<bool>,
}

/// 注入安装/重启/退出替身：只有退出门禁明确放行时才允许调用，重复调用不得多启动一次。
fn drive_authorized<I, R, Q>(
    flow: &mut UpdateRestartFlow,
    allowed: bool,
    install: I,
    relaunch: R,
    quit: Q,
) where
    I: FnOnce(&StagedUpdate) -> Result<(), String>,
    R: FnOnce(&StagedUpdate) -> Result<(), String>,
    Q: FnOnce(),
{
    if !allowed {
        return;
    }
    let Some(update) = flow.take_install_authorization() else {
        return;
    };
    if install(&update).is_err() {
        flow.install_failed();
        return;
    }
    let Some(installed) = flow.install_succeeded() else {
        return;
    };
    if relaunch(&installed).is_err() {
        flow.relaunch_failed();
        return;
    }
    if flow.quit_authorized() {
        quit();
    }
}

fn fake_effects_ok(flow: &mut UpdateRestartFlow, fake: &FakeEffects, allowed: bool) {
    drive_authorized(
        flow,
        allowed,
        |_| {
            fake.install_attempts.set(fake.install_attempts.get() + 1);
            if fake.fail_install_once.replace(false) {
                return Err("模拟安装助手启动失败".into());
            }
            fake.installs.set(fake.installs.get() + 1);
            Ok(())
        },
        |_| {
            fake.relaunch_attempts.set(fake.relaunch_attempts.get() + 1);
            if fake.fail_relaunch_once.replace(false) {
                return Err("模拟启动新版失败".into());
            }
            fake.relaunches.set(fake.relaunches.get() + 1);
            Ok(())
        },
        || fake.quits.set(fake.quits.get() + 1),
    );
}

fn assert_effects(fake: &FakeEffects, installs: usize, relaunches: usize, quits: usize) {
    assert_eq!(fake.installs.get(), installs, "install 次数");
    assert_eq!(fake.relaunches.get(), relaunches, "relaunch 次数");
    assert_eq!(fake.quits.get(), quits, "quit 次数");
}

#[test]
fn exit_during_library_switch_is_blocked_with_retry_and_never_drops_reply() {
    let mut media = MediaNotesState::new();
    media.reset_for_library();
    media.library_switch_in_flight = true;
    let video = video_with_download();
    let blockers = ExitBlockers::from_states(&video, &media);
    assert!(blockers.library_switch_in_flight && blockers.downloads_need_guard);

    let mut controller = ExitController::new();
    // 切库先发（Open 在途）时退出：优先安全拒绝并保留重试，不进入下载/保存等待。
    assert_eq!(
        controller.request(
            ExitIntent::QuitApp,
            ExitTrigger::PlatformTermination,
            blockers
        ),
        ExitDecision::BlockedLibrarySwitch {
            retry_intent: ExitIntent::QuitApp
        }
    );
    assert!(!controller.has_pending());
    assert_eq!(controller.retry_intent(), Some(ExitIntent::QuitApp));
    assert_eq!(
        controller.take_platform_reply(false),
        None,
        "立即拒绝由平台钩子单次 Cancel 回复，不进入待回复 CHECKING"
    );
    assert_eq!(controller.take_platform_reply(false), None);

    // 切库失败释放门禁后，同一重试入口可以重新进入正常退出保护。
    library_switch_open_failed(&mut media);
    assert!(!media.library_switch_in_flight);
    let retry = controller.request(
        ExitIntent::QuitApp,
        ExitTrigger::User,
        ExitBlockers::from_states(&video, &media),
    );
    assert!(matches!(
        retry,
        ExitDecision::Wait {
            gate: ExitGate::WaitDownloads,
            watchdog: None,
            ..
        }
    ));

    // 普通关窗同样被切库在途安全拒绝并留下重试意图。
    media.library_switch_in_flight = true;
    let mut close_controller = ExitController::new();
    assert_eq!(
        close_controller.request(
            ExitIntent::CloseWindow,
            ExitTrigger::User,
            ExitBlockers::from_states(&video, &media)
        ),
        ExitDecision::BlockedLibrarySwitch {
            retry_intent: ExitIntent::CloseWindow
        }
    );
    assert_eq!(
        close_controller.retry_intent(),
        Some(ExitIntent::CloseWindow)
    );

    let mut switch_state = MediaNotesState::new();
    switch_state.reset_for_library();
    assert!(matches!(
        crate::app::media_notes_switch::plan_library_switch(
            &mut switch_state,
            PathBuf::from("/tmp/another-library")
        ),
        LibrarySwitchPlan::SendNow(_)
    ));
}

#[test]
fn library_switch_completion_cancels_pending_exit_and_replies_once() {
    let mut video = video_with_download();
    video.close_guard_open = true;
    let mut media = MediaNotesState::new();
    media.reset_for_library();
    let blockers = ExitBlockers::from_states(&video, &media);

    let mut controller = ExitController::new();
    assert_eq!(
        controller.request(
            ExitIntent::QuitApp,
            ExitTrigger::PlatformTermination,
            blockers
        ),
        ExitDecision::Wait {
            pending: PendingExit {
                intent: ExitIntent::QuitApp,
                trigger: ExitTrigger::PlatformTermination,
            },
            gate: ExitGate::WaitDownloads,
            watchdog: None,
        }
    );
    // Open 完成：Attach 清理按切库优先取消等待、留重试，且只回复一次系统终止。
    media.library_switch_in_flight = true;
    let progress = controller.recheck(
        ExitBlockers::from_states(&video, &media),
        false,
    );
    match progress {
        ExitProgress::CancelLibrarySwitch(pending) => {
            assert_eq!(pending.intent, ExitIntent::QuitApp);
            assert_eq!(pending.trigger, ExitTrigger::PlatformTermination);
        }
        other => panic!("切库完成应取消退出等待，得到 {other:?}"),
    }
    assert!(!controller.has_pending());
    assert_eq!(controller.retry_intent(), Some(ExitIntent::QuitApp));
    assert_eq!(controller.take_platform_reply(false), Some(false));
    assert_eq!(controller.take_platform_reply(false), None);
    // 晚到清理/重复清理/recheck 都不再产生第二次回复或误关。
    video.finish_close_abort();
    assert_eq!(
        controller.recheck(
            ExitBlockers::from_states(&video, &media),
            false
        ),
        ExitProgress::Idle
    );
    assert_eq!(controller.take_platform_reply(false), None);

    // WaitDownloadsAbort 期间换库：同样取消并恰好回复一次。
    let mut video_abort = video_with_download();
    let mut media_abort = MediaNotesState::new();
    media_abort.reset_for_library();
    let _ = video_abort.begin_close_abort();
    let mut abort_controller = ExitController::new();
    assert!(matches!(
        abort_controller.request(
            ExitIntent::QuitApp,
            ExitTrigger::PlatformTermination,
            ExitBlockers::from_states(&video_abort, &media_abort)
        ),
        ExitDecision::Wait {
            gate: ExitGate::WaitDownloadsAbort,
            ..
        }
    ));
    media_abort.library_switch_in_flight = true;
    assert!(matches!(
        abort_controller.recheck(
            ExitBlockers::from_states(&video_abort, &media_abort),
            false
        ),
        ExitProgress::CancelLibrarySwitch(_)
    ));
    assert_eq!(abort_controller.take_platform_reply(false), Some(false));
    assert_eq!(abort_controller.take_platform_reply(false), None);

    // WaitMedia 期间换库 + 晚到媒体回包：一次回复后不会因迟到回包再回复。
    let (mut media_wait, _) = queued_save_state("等待写盘后切库");
    let mut wait_controller = ExitController::new();
    let _ = wait_controller.request(
        ExitIntent::CloseWindow,
        ExitTrigger::PlatformTermination,
        ExitBlockers::from_states(&VideoState::default(), &media_wait),
    );
    media_wait.library_switch_in_flight = true;
    assert!(matches!(
        wait_controller.media_response_progress(
            true,
            false,
            ExitBlockers::from_states(&VideoState::default(), &media_wait)
        ),
        ExitProgress::CancelLibrarySwitch(_)
    ));
    assert_eq!(wait_controller.take_platform_reply(false), Some(false));
    assert_eq!(
        wait_controller.media_response_progress(
            false,
            true,
            ExitBlockers::from_states(&VideoState::default(), &media_wait)
        ),
        ExitProgress::Idle
    );
    assert_eq!(wait_controller.take_platform_reply(true), None);
}

#[test]
fn pending_exit_timeout_failure_cancel_and_late_responses_reply_once() {
    // 1) 重复平台/用户请求幂等 + 超时取消回复一次，队列与重试入口保留。
    let (mut media, _) = queued_save_state("慢写保留");
    let blockers = ExitBlockers::from_states(&VideoState::default(), &media);
    let mut controller = ExitController::new();
    let token = match controller.request(
        ExitIntent::QuitApp,
        ExitTrigger::PlatformTermination,
        blockers,
    ) {
        ExitDecision::Wait {
            gate: ExitGate::WaitMedia,
            watchdog: Some(token),
            ..
        } => token,
        other => panic!("预期媒体等待，得到 {other:?}"),
    };
    let platform_pending = PendingExit {
        intent: ExitIntent::QuitApp,
        trigger: ExitTrigger::PlatformTermination,
    };
    assert_eq!(
        controller.request(
            ExitIntent::QuitApp,
            ExitTrigger::PlatformTermination,
            blockers
        ),
        ExitDecision::Wait {
            pending: platform_pending,
            gate: ExitGate::WaitMedia,
            watchdog: None
        }
    );
    assert_eq!(
        controller.request(ExitIntent::CloseWindow, ExitTrigger::User, blockers),
        ExitDecision::Wait {
            pending: platform_pending,
            gate: ExitGate::WaitMedia,
            watchdog: None
        }
    );
    assert_eq!(controller.timeout_watchdog(token.wrapping_add(99)), None);
    let timed_out = controller.timeout_watchdog(token).expect("令牌应超时");
    assert_eq!(timed_out, platform_pending);
    assert_eq!(controller.timeout_watchdog(token), None);
    assert_eq!(controller.retry_intent(), Some(ExitIntent::QuitApp));
    assert_eq!(media.pending_len(), 1, "超时不得清已提交队列");
    assert_eq!(controller.take_platform_reply(false), Some(false));
    assert_eq!(controller.take_platform_reply(false), None);

    // 2) 保存失败取消：回复一次 NO，迟到成功回包不再回复。
    let (mut media_fail, _) = queued_save_state("失败保留");
    let blockers_fail = ExitBlockers::from_states(&VideoState::default(), &media_fail);
    let mut fail_controller = ExitController::new();
    let _ = fail_controller.request(
        ExitIntent::QuitApp,
        ExitTrigger::PlatformTermination,
        blockers_fail,
    );
    assert!(matches!(
        fail_controller.media_response_progress(true, true, blockers_fail),
        ExitProgress::MediaFailed(PendingExit {
            trigger: ExitTrigger::PlatformTermination,
            ..
        })
    ));
    assert_eq!(fail_controller.take_platform_reply(false), Some(false));
    assert_eq!(fail_controller.take_platform_reply(false), None);
    assert_eq!(
        fail_controller.media_response_progress(true, false, blockers_fail),
        ExitProgress::Idle
    );
    assert_eq!(fail_controller.take_platform_reply(true), None);
    let _ = media_fail;

    // 3) 下载保护弹窗「继续留在软件下载」取消：回复一次 NO，晚到清理不关窗。
    let mut video_cancel = video_with_download();
    let mut cancel_controller = ExitController::new();
    let _ = cancel_controller.request(
        ExitIntent::QuitApp,
        ExitTrigger::PlatformTermination,
        ExitBlockers::from_states(&video_cancel, &MediaNotesState::new()),
    );
    assert_eq!(
        cancel_controller.cancel_user_dismiss(),
        Some(platform_pending)
    );
    assert_eq!(cancel_controller.take_platform_reply(false), Some(false));
    assert_eq!(cancel_controller.take_platform_reply(false), None);
    video_cancel.finish_close_abort();
    assert_eq!(
        cancel_controller.recheck(
            ExitBlockers::from_states(&video_cancel, &MediaNotesState::new()),
            false
        ),
        ExitProgress::Idle
    );
    assert_eq!(cancel_controller.take_platform_reply(true), None);

    // 4) 等待期间出现未提交草稿：取消并回复一次 NO；成功后迟到回包不重复回复。
    let (mut media_draft, _) = queued_save_state("等待中");
    let mut draft_controller = ExitController::new();
    let _ = draft_controller.request(
        ExitIntent::QuitApp,
        ExitTrigger::PlatformTermination,
        ExitBlockers::from_states(&VideoState::default(), &media_draft),
    );
    media_draft
        .drafts
        .insert(target(), draft_for(None, "等待期间新敲的草稿"));
    match draft_controller.media_response_progress(
        true,
        false,
        ExitBlockers::from_states(&VideoState::default(), &media_draft),
    ) {
        ExitProgress::CancelUnsavedDrafts(pending) => {
            assert_eq!(pending.trigger, ExitTrigger::PlatformTermination);
        }
        other => panic!("未提交草稿应取消退出，得到 {other:?}"),
    }
    assert_eq!(draft_controller.take_platform_reply(false), Some(false));
    assert_eq!(draft_controller.take_platform_reply(false), None);
    assert_eq!(media_draft.drafts.len(), 1);
    let _ = media;

    // 5) 正常成功：用户请求升级为平台终止后，完成恰好回复一次 YES。
    let (mut media_ok, _) = queued_save_state("成功");
    let mut ok_controller = ExitController::new();
    let _ = ok_controller.request(
        ExitIntent::CloseWindow,
        ExitTrigger::User,
        ExitBlockers::from_states(&VideoState::default(), &media_ok),
    );
    let _ = ok_controller.request(
        ExitIntent::QuitApp,
        ExitTrigger::PlatformTermination,
        ExitBlockers::from_states(&VideoState::default(), &media_ok),
    );
    take_front(&mut media_ok);
    match ok_controller.media_response_progress(
        true,
        false,
        ExitBlockers::from_states(&VideoState::default(), &media_ok),
    ) {
        ExitProgress::Complete(pending) => {
            assert_eq!(pending.intent, ExitIntent::QuitApp);
            assert_eq!(pending.trigger, ExitTrigger::PlatformTermination);
        }
        other => panic!("队列清空应完成退出，得到 {other:?}"),
    }
    assert_eq!(ok_controller.take_platform_reply(true), Some(true));
    assert_eq!(ok_controller.take_platform_reply(true), None);
    assert_eq!(
        ok_controller.media_response_progress(
            true,
            false,
            ExitBlockers::from_states(&VideoState::default(), &media_ok)
        ),
        ExitProgress::Idle
    );
    assert_eq!(ok_controller.take_platform_reply(true), None);
}

#[test]
fn update_with_draft_and_slow_save_has_zero_side_effects_until_gate_passes() {
    let update = staged_update();
    let mut flow = UpdateRestartFlow::new();
    assert!(flow.request(update.clone()));
    assert_eq!(flow.phase(), UpdateRestartPhase::Pending);

    let mut media = MediaNotesState::new();
    media.reset_for_library();
    media
        .drafts
        .insert(target(), draft_for(None, "未提交草稿不能被自动保存"));
    let fake = FakeEffects::default();
    let mut controller = ExitController::new();

    // 有草稿：取消更新重启并保留草稿/重试意图，安装/重启/退出零调用。
    let blocked = controller.request(
        ExitIntent::RestartForUpdate,
        ExitTrigger::User,
        ExitBlockers::from_states(&VideoState::default(), &media),
    );
    assert_eq!(
        blocked,
        ExitDecision::BlockedUnsavedDrafts {
            retry_intent: ExitIntent::RestartForUpdate
        }
    );
    fake_effects_ok(&mut flow, &fake, matches!(blocked, ExitDecision::AllowNow));
    assert_effects(&fake, 0, 0, 0);
    assert_eq!(fake.install_attempts.get(), 0);
    assert_eq!(flow.phase(), UpdateRestartPhase::Pending);
    assert!(media.pending_ops.is_empty());
    assert_eq!(
        media.drafts.get(&target()).map(|d| d.text.as_str()),
        Some("未提交草稿不能被自动保存")
    );

    // 草稿被显式处理掉后提交保存（慢写）：进入 WaitMedia，仍不启动安装。
    media.drafts.clear();
    let mut pending = media;
    let d = draft_for(None, "慢写中的正式保存");
    let (req, _) = pending.enqueue_media_op(
        "item_1".into(),
        target(),
        MediaNotesJobOp::Save {
            target: target(),
            draft: d.clone(),
            now: 2,
        },
        PendingRecovery::Save {
            draft: d,
            reopen_editor: true,
        },
    );
    let blockers = ExitBlockers::from_states(&VideoState::default(), &pending);
    let waiting = controller.request(ExitIntent::RestartForUpdate, ExitTrigger::User, blockers);
    let token = match waiting {
        ExitDecision::Wait {
            gate: ExitGate::WaitMedia,
            watchdog: Some(token),
            ..
        } => token,
        other => panic!("慢写应进入媒体等待，得到 {other:?}"),
    };
    // 重复点击更新按钮/重复退出不重启计时、不重复冒副作用。
    assert!(flow.request(update.clone()));
    assert_eq!(
        controller.request(ExitIntent::RestartForUpdate, ExitTrigger::User, blockers),
        ExitDecision::Wait {
            pending: PendingExit {
                intent: ExitIntent::RestartForUpdate,
                trigger: ExitTrigger::User,
            },
            gate: ExitGate::WaitMedia,
            watchdog: None
        }
    );
    fake_effects_ok(&mut flow, &fake, false);
    assert_effects(&fake, 0, 0, 0);
    assert_eq!(fake.install_attempts.get(), 0);

    // 超过旧 1.5 秒阈值仍继续等待，不吞队列也不提前安装。
    std::thread::sleep(std::time::Duration::from_millis(1600));
    assert!(controller.has_pending());
    assert_eq!(pending.front_pending_op().map(|op| op.request_id), Some(req));
    assert_effects(&fake, 0, 0, 0);

    // 保存成功回包后才放行：安装、重启、退出各恰好一次；再重复驱动也不多启动。
    take_front(&mut pending);
    let progress = controller.media_response_progress(
        true,
        false,
        ExitBlockers::from_states(&VideoState::default(), &pending),
    );
    let allowed = matches!(progress, ExitProgress::Complete(PendingExit { intent: ExitIntent::RestartForUpdate, .. }));
    assert!(allowed);
    fake_effects_ok(&mut flow, &fake, allowed);
    assert_effects(&fake, 1, 1, 1);
    assert_eq!(flow.phase(), UpdateRestartPhase::Quitting);
    fake_effects_ok(&mut flow, &fake, true);
    assert_effects(&fake, 1, 1, 1);
    assert_eq!(fake.install_attempts.get(), 1);
    assert!(!flow.request(update));
    assert!(flow.take_install_authorization().is_none());
    assert!(flow.install_succeeded().is_none());
    assert!(!flow.quit_authorized());
}

#[test]
fn update_cancel_timeout_and_install_or_relaunch_failure_are_retryable() {
    let update = staged_update();

    // 1) 下载保护中「继续留在软件下载」取消：零副作用，更新仍可重新发起。
    let mut flow = UpdateRestartFlow::new();
    let fake = FakeEffects::default();
    let mut controller = ExitController::new();
    assert!(flow.request(update.clone()));
    let video = video_with_download();
    let waiting = controller.request(
        ExitIntent::RestartForUpdate,
        ExitTrigger::User,
        ExitBlockers::from_states(&video, &MediaNotesState::new()),
    );
    assert!(matches!(
        waiting,
        ExitDecision::Wait {
            gate: ExitGate::WaitDownloads,
            ..
        }
    ));
    fake_effects_ok(&mut flow, &fake, false);
    assert_effects(&fake, 0, 0, 0);
    assert!(controller.cancel_user_dismiss().is_some());
    flow.cancel_pending();
    assert_eq!(flow.phase(), UpdateRestartPhase::Idle);

    // 2) 等待保存超时：取消退出/更新等待，保留队列与重试，安装重启零调用。
    let (mut media, _) = queued_save_state("超时保留保存");
    assert!(flow.request(update.clone()));
    let mut cancel_controller = ExitController::new();
    let token = match cancel_controller.request(
        ExitIntent::RestartForUpdate,
        ExitTrigger::PlatformTermination,
        ExitBlockers::from_states(&VideoState::default(), &media),
    ) {
        ExitDecision::Wait {
            gate: ExitGate::WaitMedia,
            watchdog: Some(token),
            ..
        } => token,
        other => panic!("预期媒体等待，得到 {other:?}"),
    };
    fake_effects_ok(&mut flow, &fake, false);
    let timed_out = cancel_controller.timeout_watchdog(token).expect("超时取消");
    assert_eq!(timed_out.trigger, ExitTrigger::PlatformTermination);
    assert_eq!(cancel_controller.take_platform_reply(false), Some(false));
    assert_eq!(cancel_controller.take_platform_reply(false), None);
    assert_eq!(media.pending_len(), 1);
    assert_effects(&fake, 0, 0, 0);
    assert_eq!(fake.install_attempts.get(), 0);
    // 队列保存完成后再重试：放行并只启动一次。
    take_front(&mut media);
    let retry = cancel_controller.request(
        ExitIntent::RestartForUpdate,
        ExitTrigger::User,
        ExitBlockers::from_states(&VideoState::default(), &media),
    );
    assert_eq!(retry, ExitDecision::AllowNow);
    fake_effects_ok(&mut flow, &fake, matches!(retry, ExitDecision::AllowNow));
    assert_effects(&fake, 1, 1, 1);

    // 3) 安装发起失败：保持可重试；重试成功只启动一次。
    let mut fail_flow = UpdateRestartFlow::new();
    let fail_fake = FakeEffects::default();
    let mut fail_controller = ExitController::new();
    assert!(fail_flow.request(update.clone()));
    let allowed = fail_controller.request(
        ExitIntent::RestartForUpdate,
        ExitTrigger::User,
        ExitBlockers::default(),
    );
    assert_eq!(allowed, ExitDecision::AllowNow);
    fail_fake.fail_install_once.set(true);
    fake_effects_ok(&mut fail_flow, &fail_fake, true);
    assert_eq!(fail_fake.install_attempts.get(), 1);
    assert_effects(&fail_fake, 0, 0, 0);
    assert_eq!(fail_fake.relaunch_attempts.get(), 0);
    assert_eq!(fail_flow.phase(), UpdateRestartPhase::Idle);
    // 重试入口可再次进入完整门禁并成功。
    assert!(fail_flow.request(update.clone()));
    assert_eq!(
        fail_controller.request(
            ExitIntent::RestartForUpdate,
            ExitTrigger::User,
            ExitBlockers::default()
        ),
        ExitDecision::AllowNow
    );
    fake_effects_ok(&mut fail_flow, &fail_fake, true);
    assert_eq!(fail_fake.install_attempts.get(), 2);
    assert_effects(&fail_fake, 1, 1, 1);

    // 4) 重启拉起失败：不退出、保持可用可重试；重试成功只退出一次。
    let mut rel_flow = UpdateRestartFlow::new();
    let rel_fake = FakeEffects::default();
    assert!(rel_flow.request(update.clone()));
    rel_fake.fail_relaunch_once.set(true);
    fake_effects_ok(&mut rel_flow, &rel_fake, true);
    assert_eq!(rel_fake.install_attempts.get(), 1);
    assert_eq!(rel_fake.relaunch_attempts.get(), 1);
    assert_effects(&rel_fake, 1, 0, 0);
    assert_eq!(rel_flow.phase(), UpdateRestartPhase::Idle);
    assert!(rel_flow.request(update.clone()));
    fake_effects_ok(&mut rel_flow, &rel_fake, true);
    assert_eq!(rel_fake.install_attempts.get(), 2);
    assert_eq!(rel_fake.relaunch_attempts.get(), 2);
    assert_effects(&rel_fake, 2, 1, 1);

    // 5) 正常只一次（无草稿/无等待）：重复安装/重启/退出授权全部幂等。
    let mut once_flow = UpdateRestartFlow::new();
    let once_fake = FakeEffects::default();
    let mut once_controller = ExitController::new();
    assert!(once_flow.request(update.clone()));
    let allowed = once_controller.request(
        ExitIntent::RestartForUpdate,
        ExitTrigger::User,
        ExitBlockers::default(),
    );
    assert_eq!(allowed, ExitDecision::AllowNow);
    fake_effects_ok(&mut once_flow, &once_fake, true);
    assert_effects(&once_fake, 1, 1, 1);
    fake_effects_ok(&mut once_flow, &once_fake, true);
    assert_effects(&once_fake, 1, 1, 1);
    assert_eq!(once_fake.install_attempts.get(), 1);
    assert_eq!(once_fake.relaunch_attempts.get(), 1);
    assert!(!once_flow.request(update));
}

#[test]
fn update_waiting_platform_termination_replies_once_after_install_completion() {
    let update = staged_update();
    let mut flow = UpdateRestartFlow::new();
    assert!(flow.request(update));
    let (mut media, _) = queued_save_state("平台终止叠加更新");
    let blockers = ExitBlockers::from_states(&VideoState::default(), &media);
    let mut controller = ExitController::new();
    let token = match controller.request(
        ExitIntent::RestartForUpdate,
        ExitTrigger::User,
        blockers,
    ) {
        ExitDecision::Wait {
            gate: ExitGate::WaitMedia,
            watchdog: Some(token),
            ..
        } => token,
        other => panic!("预期媒体等待，得到 {other:?}"),
    };
    let upgraded = match controller.request(
        ExitIntent::QuitApp,
        ExitTrigger::PlatformTermination,
        blockers,
    ) {
        ExitDecision::Wait {
            pending,
            watchdog: None,
            ..
        } => pending,
        other => panic!("重复/平台请求应幂等等待，得到 {other:?}"),
    };
    assert_eq!(upgraded.intent, ExitIntent::RestartForUpdate);
    assert_eq!(upgraded.trigger, ExitTrigger::PlatformTermination);
    assert_eq!(
        controller.timeout_watchdog(token.wrapping_add(1)),
        None,
        "升级触发源不重启旧看门狗"
    );
    take_front(&mut media);
    let progress = controller.media_response_progress(
        true,
        false,
        ExitBlockers::from_states(&VideoState::default(), &media),
    );
    assert!(matches!(
        progress,
        ExitProgress::Complete(PendingExit {
            intent: ExitIntent::RestartForUpdate,
            trigger: ExitTrigger::PlatformTermination
        })
    ));
    let fake = FakeEffects::default();
    fake_effects_ok(&mut flow, &fake, true);
    assert_effects(&fake, 1, 1, 1);
    // 提交出口消费唯一一次系统终止回复；重复/晚到路径不再回复。
    assert_eq!(controller.take_platform_reply(true), Some(true));
    assert_eq!(controller.take_platform_reply(true), None);
    assert_eq!(controller.take_platform_reply(false), None);
    assert_eq!(fake.install_attempts.get(), 1);
    assert_eq!(fake.relaunch_attempts.get(), 1);
}

#[test]
fn installing_and_relaunching_report_visible_exit_prompt_scope() {
    let mut flow = UpdateRestartFlow::new();
    assert!(!flow.is_installing_or_relaunching());
    assert!(flow.request(staged_update()));
    assert!(!flow.is_installing_or_relaunching(), "Pending 尚无安装副作用，不显示安装中提示");
    assert!(flow.take_install_authorization().is_some());
    assert!(flow.is_installing_or_relaunching());
    assert!(flow.install_succeeded().is_some());
    assert!(flow.is_installing_or_relaunching());
    assert!(flow.quit_authorized());
    assert!(
        !flow.is_installing_or_relaunching(),
        "Quitting 已进入最终退出，由提交看门狗兜底"
    );
}

#[test]
fn new_download_during_abort_cleanup_never_inherits_consent() {
    let mut video = video_with_download();
    video.close_guard_open = true;
    let _ = video.begin_close_abort().expect("首次中断");
    // 清理尚未完成时新下载开始：必须让旧的一次性放行失效。
    video.note_download_started();
    video.downloads.insert(
        ("item_1".into(), "v1".into()),
        crate::VideoDlUi {
            cancel: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            downloaded: 0,
            total: Some(100),
            speed_bps: None,
            phase: "resolve",
            cancelling: false,
            auto_play: false,
        },
    );
    video.finish_close_abort();
    assert!(
        !video.allow_close_with_downloads,
        "清理期间开始的新下载不得继承旧同意"
    );
    let blockers = ExitBlockers::from_states(&video, &MediaNotesState::new());
    assert!(blockers.downloads_need_guard);
}

#[test]
fn update_and_windows_session_end_source_contract() {
    let update = include_str!("../../src/app/update.rs");
    assert!(
        !update.contains("cx.quit(")
            && !update.contains("start_windows_install")
            && !update.contains("start_mac_install")
            && !update.contains("run_mac_install")
            && !update.contains("spawn_mac_relaunch")
            && !update.contains("schedule_quit_after_install"),
        "update.rs 不得提前启动安装/重启或直接 cx.quit"
    );
    let restart = include_str!("../../src/app/update_restart.rs");
    let auth_start = restart
        .find("pub(crate) fn start_authorized_update_restart")
        .expect("应有统一授权安装入口");
    let auth_end = restart[auth_start..]
        .find("fn update_restart_install_failed")
        .map(|ix| auth_start + ix)
        .unwrap_or(restart.len());
    let auth = &restart[auth_start..auth_end];
    let take_ix = auth.find("take_install_authorization").unwrap();
    for needle in [
        "start_windows_install",
        "start_mac_install",
        "run_mac_install",
        "spawn_mac_relaunch",
    ] {
        let ix = auth
            .find(needle)
            .unwrap_or_else(|| panic!("授权入口应包含 {needle}"));
        assert!(take_ix < ix, "必须先取得安装授权再调用 {needle}");
    }
    assert!(!restart.contains("cx.quit("), "更新重启不得绕过统一提交出口");
    assert!(restart.contains("finish_committed_app_quit"));
    assert!(restart.contains("relaunch_failed"));
    assert!(restart.contains("install_failed"));

    let exit_guard = include_str!("../../src/app/exit_guard.rs");
    assert!(exit_guard.contains("take_platform_reply"));
    assert!(exit_guard.contains("settle_exit_for_library_switch"));
    assert!(exit_guard.contains("finish_committed_app_quit"));
    assert!(exit_guard.contains("request_app_terminate"));
    assert!(
        !exit_guard.contains("cx.quit("),
        "退出触发必须收口到 quit_guard::request_app_terminate"
    );
    assert!(exit_guard.contains("arm_commit_exit_watchdog"));
    assert!(
        exit_guard.contains("is_installing_or_relaunching"),
        "Installing/Relaunching 阶段关窗/退出需给出可见提示"
    );
    assert!(!exit_guard.contains("pub(crate) fn clear(&mut self)"));
    let run = include_str!("../../src/app/run.rs");
    assert!(run.contains("request_app_terminate"));
    assert!(!run.contains("cx.quit("), "run.rs 的退出也必须走统一入口");
    let library = include_str!("../../src/app/library.rs");
    assert!(!library.contains("self.exit.clear()"));
    assert!(library.contains("settle_exit_for_library_switch"));

    let quit_guard = include_str!("../../src/platform/quit_guard.rs");
    for needle in [
        "WM_QUERYENDSESSION",
        "SetWindowLongPtrW",
        "subclass_wnd_proc",
        "handle_windows_session_end",
        "arm_commit_exit_watchdog",
        "std::process::exit(0)",
    ] {
        assert!(quit_guard.contains(needle), "平台退出钩子应包含 {needle}");
    }
    let session_end = include_str!("../../src/app/session_end.rs");
    assert!(session_end.contains("ExitBlockers"));
    assert!(session_end.contains("block_with_retry"));
    assert!(session_end.contains("update_restart.cancel_pending"));
    let macos = include_str!("../../src/update_install/macos.rs");
    assert!(macos.contains("while kill -0 {old_pid}"));
    assert!(!macos.contains("sleep 2; open -n"));
    for needle in ["run_capture", "MacSwapFailure", "RollbackFailed"] {
        assert!(macos.contains(needle), "macOS 安装重试/回滚契约应包含 {needle}");
    }
    assert!(
        !macos.contains(".output()") && !macos.contains(".status()"),
        "macOS 安装子进程必须走带超时的 run_capture，禁止无超时阻塞"
    );
}
