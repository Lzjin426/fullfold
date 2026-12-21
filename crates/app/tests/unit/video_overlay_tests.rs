//! 视频放大灯箱页内标注浮层：IPC 解析/代次边界、草稿暂存、状态绑定与页面模板回归。

use super::*;
use crate::app::exit_guard::{
    ExitBlockers, ExitController, ExitDecision, ExitGate, ExitIntent, ExitProgress, ExitTrigger,
};
use crate::app::media_notes_switch::{
    DeferredSwitchStep, LibrarySwitchPlan, plan_library_switch, take_deferred_library_switch,
};
use crate::platform::webview::js_escape::{safe_json_string, safe_json_value};
use crate::platform::webview::{parse_video_ipc_message, VideoIpcEvent, VideoPage, VideoPlayerOptions};
use crate::state::media_notes::{
    MediaNoteTarget, OverlayStashOutcome, apply_overlay_stash_draft, overlay_draft_blocks_save,
};
use crate::state::media_notes_queue::MediaNotesDraftIssue;
use crate::state::video::VideoState;
use fullfold_core::VideoNote;

fn video_note(id: &str, at_ms: u64, text: &str) -> VideoNote {
    VideoNote {
        id: id.into(),
        video_id: "v1".into(),
        at_ms,
        text: text.into(),
        created_at: 100,
        updated_at: 0,
    }
}

#[::core::prelude::v1::test]
fn overlay_ipc_parses_note_operations_and_rejects_malformed_payloads() {
    assert_eq!(
        parse_video_ipc_message(
            r#"{"type":"video-note-add","video_id":"v1","op_id":"op_1","at_ms":0,"text":"零点"}"#
        ),
        Some(VideoIpcEvent::NoteAdd {
            video_id: "v1".into(),
            op_id: "op_1".into(),
            at_ms: 0,
            text: "零点".into(),
        })
    );
    assert_eq!(
        parse_video_ipc_message(
            r#"{"type":"video-note-update","video_id":"v1","op_id":"op2","note_id":"mn_1","text":"改"}"#
        ),
        Some(VideoIpcEvent::NoteUpdate {
            video_id: "v1".into(),
            op_id: "op2".into(),
            note_id: "mn_1".into(),
            text: "改".into(),
        })
    );
    assert_eq!(
        parse_video_ipc_message(
            r#"{"type":"video-note-delete","video_id":"v1","op_id":"op3","note_id":"mn_1"}"#
        ),
        Some(VideoIpcEvent::NoteDelete {
            video_id: "v1".into(),
            op_id: "op3".into(),
            note_id: "mn_1".into(),
        })
    );
    assert_eq!(
        parse_video_ipc_message(
            r#"{"type":"video-note-stash","video_id":"v1","note_id":null,"at_ms":900,"text":"草稿"}"#
        ),
        Some(VideoIpcEvent::NoteStash {
            video_id: "v1".into(),
            note_id: None,
            at_ms: 900,
            text: "草稿".into(),
        })
    );
    assert_eq!(
        parse_video_ipc_message(r#"{"type":"video-note-close","video_id":"v1"}"#),
        Some(VideoIpcEvent::NoteClose {
            video_id: "v1".into(),
        })
    );
    assert_eq!(
        parse_video_ipc_message(
            r#"{"type":"video-note-jump","video_id":"v1","note_id":"mn_1"}"#
        ),
        Some(VideoIpcEvent::NoteJump {
            video_id: "v1".into(),
            note_id: "mn_1".into(),
        })
    );
    assert_eq!(
        parse_video_ipc_message(
            r#"{"type":"video-note-editing","video_id":"v1","editing":true}"#
        ),
        Some(VideoIpcEvent::NoteEditing {
            video_id: "v1".into(),
            editing: true,
        })
    );
    assert_eq!(
        parse_video_ipc_message(
            r#"{"type":"video-note-flush","video_id":"v1","flush_id":12,"editing":true,"pending_save":false,"note_id":"mn_1","at_ms":900,"text":"冲刷"}"#
        ),
        Some(VideoIpcEvent::NoteFlush {
            video_id: "v1".into(),
            flush_id: 12,
            editing: true,
            pending_save: false,
            note_id: Some("mn_1".into()),
            at_ms: 900,
            text: "冲刷".into(),
        })
    );
    // 非法目标 / 操作号 / 记录 ID / 缺字段一律拒绝，不吞异常输入。
    for bad in [
        r#"{"type":"video-note-add","video_id":"../bad","op_id":"op1","at_ms":1,"text":"x"}"#,
        r#"{"type":"video-note-add","video_id":"v1","op_id":"","at_ms":1,"text":"x"}"#,
        r#"{"type":"video-note-add","video_id":"v1","op_id":"a b","at_ms":1,"text":"x"}"#,
        r#"{"type":"video-note-add","video_id":"v1","op_id":"op1","at_ms":-1,"text":"x"}"#,
        r#"{"type":"video-note-add","video_id":"v1","op_id":"op1","at_ms":1}"#,
        r#"{"type":"video-note-update","video_id":"v1","op_id":"op1","note_id":"","text":"x"}"#,
        r#"{"type":"video-note-delete","video_id":"v1","op_id":"op1"}"#,
        r#"{"type":"video-note-editing","video_id":"v1","editing":"yes"}"#,
        r#"{"type":"video-note-flush","video_id":"v1","flush_id":0,"editing":true,"pending_save":false,"note_id":null,"at_ms":0,"text":""}"#,
        r#"{"type":"video-note-flush","video_id":"v1","flush_id":1,"editing":"yes","pending_save":false,"note_id":null,"at_ms":0,"text":""}"#,
        r#"{"type":"video-note-flush","video_id":"v1","flush_id":1,"editing":true,"pending_save":false,"note_id":null,"at_ms":0}"#,
    ] {
        assert_eq!(parse_video_ipc_message(bad), None, "应拒绝：{bad}");
    }
}

#[::core::prelude::v1::test]
fn overlay_draft_stash_preserves_edit_identity_and_never_drops_text() {
    let existing = video_note("mn_1", 1200, "旧文字");
    let draft = overlay_draft_stash(Some(&existing), 9999, "  新文字  ", 5000);
    assert_eq!(draft.edit_id.as_deref(), Some("mn_1"));
    assert_eq!(draft.at_ms, 1200);
    assert_eq!(draft.created_at, 100);
    assert_eq!(draft.text, "  新文字  ", "暂存绝不静默截断/trim 用户输入");

    let orphan = overlay_draft_stash(None, 777, "记录已不在", 5000);
    assert!(orphan.is_new());
    assert_eq!(orphan.at_ms, 777);
    assert_eq!(orphan.text, "记录已不在");

    for issue in [
        MediaNotesDraftIssue::Empty,
        MediaNotesDraftIssue::TooLong { count: 801 },
        MediaNotesDraftIssue::TooMany { existing: 200 },
        MediaNotesDraftIssue::MissingEdit,
    ] {
        assert!(!overlay_issue_message(&issue).is_empty());
    }
}

#[::core::prelude::v1::test]
fn overlay_state_bindings_are_isolated_and_reset_with_library() {
    let target_a = MediaNoteTarget::video("cap_a", "v0");
    let target_b = MediaNoteTarget::video("cap_b", "v0");
    let mut state = MediaNotesState::new();
    state.track_video_overlay_op(7, target_a.clone(), "op1".into());
    state.track_video_overlay_op(8, target_b.clone(), "op2".into());
    state.video_overlay_editing = true;
    state.video_overlay_draft_synced = false;
    state.video_overlay_flush_inflight = Some(11);
    state.video_overlay_teardown_target = Some(MediaNoteTarget::video("cap_a", "v0"));
    assert_eq!(
        state.take_video_overlay_op(7),
        Some(crate::state::media_notes::VideoOverlayOpBinding {
            target: target_a,
            op_id: "op1".into(),
        })
    );
    assert_eq!(state.take_video_overlay_op(7), None, "结果只消费一次");
    assert!(state.take_video_overlay_op(8).is_some());
    state.reset_for_library();
    assert!(!state.video_overlay_editing);
    assert!(state.video_overlay_draft_synced);
    assert!(state.video_overlay_flush_inflight.is_none());
    assert!(state.video_overlay_teardown_target.is_none());
    assert!(state.video_overlay_ops.is_empty());
}

#[::core::prelude::v1::test]
fn overlay_stash_conflict_preserves_both_drafts_and_restores_deferred() {
    let target = MediaNoteTarget::video("cap_a", "v1");
    let mut state = MediaNotesState::new();
    let existing = video_note("mn_a", 1200, "旧草稿");
    let mut draft_a = overlay_draft_stash(Some(&existing), 1200, "A 的新文字", 100);
    assert_eq!(
        apply_overlay_stash_draft(&mut state, target.clone(), draft_a.clone()),
        OverlayStashOutcome::Stored
    );
    // 同一 edit_id 正常覆盖，不产生冲突。
    draft_a.text = "A 更新".into();
    assert_eq!(
        apply_overlay_stash_draft(&mut state, target.clone(), draft_a),
        OverlayStashOutcome::Stored
    );
    assert_eq!(state.drafts.get(&target).unwrap().text, "A 更新");
    assert!(state.deferred_drafts.is_empty());

    // 不同 edit_id 的非空草稿：旧 A 移入待恢复，新 B 保留为活动草稿。
    let mut draft_b = overlay_draft_stash(None, 2000, "B 的新文字", 200);
    draft_b.edit_id = Some("mn_b".into());
    assert_eq!(
        apply_overlay_stash_draft(&mut state, target.clone(), draft_b.clone()),
        OverlayStashOutcome::ConflictDeferred
    );
    assert_eq!(state.drafts.get(&target).unwrap().text, "B 的新文字");
    assert_eq!(state.deferred_drafts.len(), 1);
    assert_eq!(state.deferred_drafts[0].1.text, "A 更新");

    // 尝试用空文本取消不同 edit_id 的草稿不能删掉现有内容。
    let mut clear_other = overlay_draft_stash(None, 2000, "", 210);
    clear_other.edit_id = Some("mn_c".into());
    assert_eq!(
        apply_overlay_stash_draft(&mut state, target.clone(), clear_other),
        OverlayStashOutcome::PreservedExisting
    );
    assert_eq!(state.drafts.get(&target).unwrap().text, "B 的新文字");
    assert_eq!(state.deferred_drafts.len(), 1, "旧草稿仍安全待恢复");

    // 同 edit_id 取消当前 B 后恢复待恢复的 A 草稿，文字不丢。
    let mut clear_b = overlay_draft_stash(None, 2000, "", 220);
    clear_b.edit_id = Some("mn_b".into());
    let outcome = apply_overlay_stash_draft(&mut state, target.clone(), clear_b);
    assert_eq!(outcome, OverlayStashOutcome::RestoredDeferred);
    assert_eq!(state.drafts.get(&target).unwrap().text, "A 更新");
    assert!(state.deferred_drafts.is_empty());

    // 保存入队保护：不同 edit_id 的非空活动草稿阻止直接覆盖/删除。
    let mut incoming_b = overlay_draft_stash(None, 3000, "B 保存", 300);
    incoming_b.edit_id = Some("mn_b".into());
    let mut active_a = overlay_draft_stash(Some(&existing), 1200, "A 新文字", 301);
    active_a.edit_id = Some("mn_a".into());
    assert!(overlay_draft_blocks_save(Some(&active_a), &incoming_b));
    assert!(!overlay_draft_blocks_save(Some(&incoming_b), &incoming_b));
    let empty_existing = NoteDraft::new_video(0, 0);
    assert!(!overlay_draft_blocks_save(Some(&empty_existing), &incoming_b));
    assert!(!overlay_draft_blocks_save(None, &incoming_b));
}

fn exit_controller_pending(intent: ExitIntent) -> crate::app::exit_guard::PendingExit {
    crate::app::exit_guard::PendingExit {
        intent,
        trigger: ExitTrigger::User,
    }
}

#[::core::prelude::v1::test]
fn overlay_lifecycle_wiring_stays_consistent_across_entry_exit_and_fallbacks() {
    let actions = include_str!("../../src/app/video_actions.rs");
    let layout = include_str!("../../src/app/layout.rs");
    let messages_video = include_str!("../../src/app/messages_video.rs");
    let medias = include_str!("../../src/app/media_notes.rs");
    let switch = include_str!("../../src/app/media_notes_switch.rs");
    let guard = include_str!("../../src/app/exit_guard.rs");
    let panel = include_str!("../../src/ui/media_notes_panel.rs");
    let editor = include_str!("../../src/ui/media_notes.rs");
    let lightbox = include_str!("../../src/ui/video/lightbox.rs");
    let flow = include_str!("../../src/app/media_notes_overlay_flow.rs");
    let pump = include_str!("../../src/app/video_ipc_pump.rs");
    assert!(pump.contains("video_overlay_teardown_target"));
    assert!(pump.contains("NoteFlush"));
    assert!(actions.matches("teardown_current_video_lightbox").count() >= 2);
    assert!(layout.contains("teardown_current_video_lightbox"));
    assert!(messages_video.contains("self.video.lightbox.is_none()"));
    assert!(panel.contains("video_overlay_usable"));
    assert!(editor.contains("video_overlay_usable"));
    assert!(lightbox.contains("video_overlay_target_usable"));
    assert!(medias.matches("media_notes_video_ready_error").count() >= 3);
    assert!(switch.contains("video_overlay_flush_inflight"));
    assert!(switch.contains("video_overlay_needs_flush"));
    assert!(guard.contains("ensure_video_overlay_flush_started"));
    assert!(guard.contains("WaitOverlayFlush"));
    assert!(flow.contains("ensure_video_overlay_flush_started"));
    assert!(flow.contains("handle_overlay_flush"));
    assert!(flow.contains("teardown_video_lightbox_overlay"));
}

#[::core::prelude::v1::test]
fn overlay_flush_and_unsynced_input_are_exit_and_switch_barriers() {
    let mut state = MediaNotesState::new();
    state.video_overlay_editing = true;
    state.video_overlay_draft_synced = false;
    let blockers = ExitBlockers::from_states(&VideoState::default(), &state);
    assert!(blockers.overlay_flush_pending);
    assert!(blockers.has_any());
    let mut controller = ExitController::new();
    let decision = controller.request(ExitIntent::QuitApp, ExitTrigger::User, blockers);
    assert!(matches!(
        decision,
        ExitDecision::Wait {
            gate: ExitGate::WaitOverlayFlush,
            watchdog: Some(_),
            ..
        }
    ));
    state.video_overlay_draft_synced = true;
    state.video_overlay_flush_inflight = None;
    let progress = controller.recheck(
        ExitBlockers::from_states(&VideoState::default(), &state),
        false,
    );
    assert!(matches!(progress, ExitProgress::Complete(_)));

    let mut timeout_state = MediaNotesState::new();
    timeout_state.video_overlay_editing = true;
    timeout_state.video_overlay_draft_synced = false;
    timeout_state.video_overlay_flush_inflight = Some(5);
    let mut timeout_controller = ExitController::new();
    let decision = timeout_controller.request(
        ExitIntent::CloseWindow,
        ExitTrigger::User,
        ExitBlockers::from_states(&VideoState::default(), &timeout_state),
    );
    let watchdog = match decision {
        ExitDecision::Wait {
            gate: ExitGate::WaitOverlayFlush,
            watchdog: Some(token),
            ..
        } => token,
        other => panic!("应进入页内草稿冲刷等待，实际：{other:?}"),
    };
    assert_eq!(
        timeout_controller.recheck(
            ExitBlockers::from_states(&VideoState::default(), &timeout_state),
            false
        ),
        ExitProgress::Waiting {
            pending: exit_controller_pending(ExitIntent::CloseWindow),
            gate: ExitGate::WaitOverlayFlush,
            watchdog: None,
        }
    );
    assert!(timeout_controller.timeout_watchdog(watchdog).is_some());
    assert_eq!(timeout_controller.retry_intent(), Some(ExitIntent::CloseWindow));

    let path = std::path::PathBuf::from("example-library");
    state.video_overlay_editing = true;
    state.video_overlay_draft_synced = false;
    state.video_overlay_flush_inflight = Some(9);
    assert!(matches!(
        plan_library_switch(&mut state, path.clone()),
        LibrarySwitchPlan::Deferred(_)
    ));
    assert!(matches!(
        take_deferred_library_switch(&mut state),
        DeferredSwitchStep::None
    ));
    state.video_overlay_flush_inflight = None;
    assert!(matches!(
        take_deferred_library_switch(&mut state),
        DeferredSwitchStep::Blocked(_)
    ));
    assert!(state.deferred_library_switch.is_none());
    assert!(matches!(
        plan_library_switch(&mut state, path),
        LibrarySwitchPlan::Blocked(_)
    ));
}

#[::core::prelude::v1::test]
fn overlay_json_serializer_escapes_script_sensitive_characters() {
    let value = serde_json::json!({
        "text": "</script>&\u{2028}\u{2029}",
    });
    let json = safe_json_value(&value);
    assert!(!json.contains("</script>"));
    assert!(json.contains("\\u003c/script\\u003e"));
    assert!(json.contains("\\u0026"));
    assert!(json.contains("\\u2028") && json.contains("\\u2029"));
    let text = safe_json_string("</script>&\u{2028}\u{2029}");
    assert!(!text.contains("</script>"));
    assert!(text.contains("\\u003c/script\\u003e"));
    assert!(text.contains("\\u0026"));
    assert!(text.contains("\\u2028") && text.contains("\\u2029"));
}

#[::core::prelude::v1::test]
fn player_page_embeds_frosted_overlay_without_truncation_or_native_control_damage() {
    let page = VideoPage {
        video_id: "v1".into(),
        file: "videos/v1.mp4".into(),
        poster: None,
        title: "示例".into(),
        autoplay: true,
        resume_ms: None,
        is_gif: false,
        native_controls: false,
    };
    let html = crate::platform::webview::video_player::render_player_html(
        &page,
        &VideoPlayerOptions::default(),
        9,
        true,
    );
    for expected in [
        "id=\"ffnote\"",
        "role=\"dialog\"",
        "aria-label",
        "backdrop-filter",
        "-webkit-backdrop-filter",
        "ffnote-light",
        "ffnote-dark",
        "window.__ffNoteSync",
        "window.__ffNoteResult",
        "video-note-add",
        "video-note-update",
        "video-note-delete",
        "video-note-stash",
        "video-note-flush",
        "video-note-close",
        "video-note-editing",
        "overlay:1",
        "overlay:0",
        "overlay:teardown",
        "overlay:add",
        "overlay:flush:",
        "if(ffn.open&&(ffn.editing||ffnInInput(e.target)))",
        "if(ffn.open&&e.key==='Escape'&&!e.isComposing)",
        "fnWheelInOverlay",
        "pausedForEdit",
        "ffnPauseForEdit",
        "ffnResumeAfterEdit",
        "ffnFlushStash",
        "visibilitychange",
        "var ffnGen=9;",
        "v.addEventListener('play'",
        "v.addEventListener('pause'",
    ] {
        assert!(html.contains(expected), "播放页应包含 {expected}");
    }
    assert!(!html.contains("maxlength"), "不得用 HTML maxlength 截断标注");
    assert!(!html.contains("<button"), "页内浮层使用可聚焦 div 语义，不新增播放器按钮");
    assert!(
        !html.contains("controls=false") && !html.contains("v.controls"),
        "页内浮层不得改写原生 controls"
    );
    assert_eq!(html.matches("</script>").count(), 1, "仍保持单一脚本块");
}

#[::core::prelude::v1::test]
fn overlay_js_fixture_matches_rendered_player_script() {
    let page = VideoPage {
        video_id: "v1".into(),
        file: "videos/v1.mp4".into(),
        poster: None,
        title: "示例".into(),
        autoplay: false,
        resume_ms: None,
        is_gif: false,
        native_controls: false,
    };
    let html = crate::platform::webview::video_player::render_player_html(
        &page,
        &VideoPlayerOptions::default(),
        7,
        true,
    );
    let script = html
        .split_once("<script>")
        .and_then(|(_, rest)| rest.split_once("</script>"))
        .map(|(body, _)| body)
        .expect("播放页应含内联脚本");
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/js/video_overlay_player_fixture.js");
    if std::env::var_os("UPDATE_VIDEO_OVERLAY_FIXTURE").is_some() {
        std::fs::write(&fixture, script).unwrap();
    }
    let saved = std::fs::read_to_string(&fixture)
        .expect("应提交 video_overlay_player_fixture.js 供 node --test 直接运行");
    assert_eq!(
        saved, script,
        "JS 夹具必须与 render_player_html 实际生成的脚本一致；更新后重跑本测试"
    );
}

#[::core::prelude::v1::test]
fn overlay_js_dom_harness_covers_add_edit_delete_errors_and_keyboard_guard() {
    let page = VideoPage {
        video_id: "v1".into(),
        file: "videos/v1.mp4".into(),
        poster: None,
        title: "示例".into(),
        autoplay: false,
        resume_ms: None,
        is_gif: false,
        native_controls: false,
    };
    let html = crate::platform::webview::video_player::render_player_html(
        &page,
        &VideoPlayerOptions::default(),
        7,
        true,
    );
    let script = html
        .split_once("<script>")
        .and_then(|(_, rest)| rest.split_once("</script>"))
        .map(|(body, _)| body)
        .expect("播放页应含内联脚本");
    let tmp = tempfile::tempdir().unwrap();
    let script_path = tmp.path().join("video_overlay_player.js");
    std::fs::write(&script_path, script).unwrap();
    let harness = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/js/video_overlay_test.cjs");
    let output = match std::process::Command::new("node")
        .arg(&harness)
        .arg(&script_path)
        .output()
    {
        Ok(out) => out,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            eprintln!("skip node video overlay harness: node not found");
            return;
        }
        Err(err) => panic!("failed to launch node overlay harness: {err}"),
    };
    assert!(
        output.status.success(),
        "video overlay JS harness failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
