//! 视频放大灯箱页内标注浮层：IPC 解析/代次边界、草稿暂存、状态绑定与页面模板回归。

use super::*;
use crate::platform::webview::{parse_video_ipc_message, VideoIpcEvent, VideoPage, VideoPlayerOptions};
use crate::state::media_notes::MediaNoteTarget;
use crate::state::media_notes_queue::MediaNotesDraftIssue;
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
    assert!(state.video_overlay_ops.is_empty());
}

#[::core::prelude::v1::test]
fn overlay_json_serializer_escapes_script_sensitive_characters() {
    let json = overlay_js_json(&serde_json::json!({
        "text": "</script>&\u{2028}\u{2029}",
    }));
    assert!(!json.contains("</script>"));
    assert!(json.contains("\\u003c/script\\u003e"));
    assert!(json.contains("\\u0026"));
    assert!(json.contains("\\u2028") && json.contains("\\u2029"));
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
        "video-note-close",
        "video-note-editing",
        "overlay:1",
        "overlay:0",
        "overlay:add",
        "if(ffn.open&&(ffn.editing||ffnInInput(e.target)))",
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
