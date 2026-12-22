//! 启动闪退通知卡状态与无阻断/不抢焦点约束回归（由 `state/crash.rs` 挂载）。

use super::*;
use crate::crash_report::{CrashRecord, CRASH_TITLE_PREFIX};
use crate::ui::notifications::{NoticeCenter, Tone};
use web_time::Instant;

fn sample_record() -> CrashRecord {
    CrashRecord {
        app_version: "0.1.8".to_string(),
        os_version: "Windows 11".to_string(),
        thread: "main".to_string(),
        location: "crates/app/src/ui/foo.rs:12:3".to_string(),
        sanitized_message: "boom at <path>".to_string(),
        timestamp: "2026-12-22T00:00:00Z".to_string(),
    }
}

#[::core::prelude::v1::test]
fn ignore_clears_pending_and_invalidates_late_results() {
    let mut state = CrashNoticeState::new(Some(sample_record()));
    assert!(state.has_pending());
    let (generation, _record) = state.begin_send().unwrap();
    assert!(state.sending);
    state.ignore();
    assert!(!state.has_pending());
    assert!(!state.sending);
    assert!(!state.preview_open);
    assert!(state.error.is_none());
    // 忽略后迟到的成功/失败回包都不能命中当前状态，也不会再弹卡。
    assert!(!state.succeed_send(generation));
    assert!(!state.fail_send(generation, "late".to_string()));
    assert!(!state.has_pending());
}

#[::core::prelude::v1::test]
fn send_lifecycle_success_and_failure_keep_card_retryable() {
    let mut state = CrashNoticeState::new(Some(sample_record()));
    let (generation, record) = state.begin_send().unwrap();
    assert_eq!(record, sample_record());
    assert!(state.sending);
    assert!(state.begin_send().is_none(), "发送中禁止重复提交");
    assert!(!state.fail_send(generation + 99, "stale".to_string()));
    assert!(state.sending, "过期代次不能结束发送态");

    // 失败/离线：保留待报与卡片，记录温和原因供重试。
    assert!(state.fail_send(generation, crate::i18n::t("网络连接失败，请检查网络后重试").to_string()));
    assert!(!state.sending);
    assert_eq!(state.error.as_deref(), Some(crate::i18n::t("网络连接失败，请检查网络后重试")));
    assert!(state.has_pending());

    // 重试期间可展开预览；发送中不可切换。
    let (generation2, _) = state.begin_send().unwrap();
    assert!(state.error.is_none());
    let before = state.preview_open;
    state.toggle_preview();
    assert_eq!(state.preview_open, before, "发送中不切换预览");
    assert!(state.succeed_send(generation2));
    assert!(!state.has_pending());
    assert!(!state.sending);
    assert!(!state.preview_open);
    assert!(state.error.is_none());
    // 连续迟到回包忽略。
    assert!(!state.succeed_send(generation2));
}

#[::core::prelude::v1::test]
fn preview_and_card_copy_describe_crash_without_library_content() {
    let mut state = CrashNoticeState::new(Some(sample_record()));
    assert!(!state.card_title().is_empty());
    assert!(!state.card_body().is_empty());
    state.toggle_preview();
    assert!(state.preview_open);
    let preview = state.preview_text();
    let first_line = preview.lines().next().unwrap_or("");
    assert!(first_line.starts_with(CRASH_TITLE_PREFIX), "preview={preview}");
    assert!(first_line.contains("0.1.8"));
    assert!(preview.contains("软件版本：0.1.8"));
    assert!(!state.card_title().is_empty());
}

#[::core::prelude::v1::test]
fn notice_center_keeps_single_persistent_crash_card_and_removes_on_ignore() {
    let mut notices = NoticeCenter::new();
    let now = Instant::now();
    notices.push_card(
        CRASH_NOTICE_KEY,
        "上次 Fullfold 似乎异常退出了",
        "摘要说明",
        Tone::Neutral,
        None,
        now,
    );
    assert_eq!(notices.cards.len(), 1);
    assert_eq!(notices.cards[0].key, CRASH_NOTICE_KEY);
    assert!(notices.cards[0].action.is_none(), "卡片动作由自定义卡内按钮承载");
    // 连续崩溃/重复触发同 key 只更新，不堆叠。
    notices.push_card(
        CRASH_NOTICE_KEY,
        "上次 Fullfold 似乎异常退出了",
        "摘要说明",
        Tone::Neutral,
        None,
        now,
    );
    assert_eq!(notices.cards.len(), 1);
    notices.remove_card(CRASH_NOTICE_KEY);
    assert!(notices.cards.is_empty());
}

#[::core::prelude::v1::test]
fn crash_card_render_is_non_modal_and_never_grabs_focus_or_keys() {
    let ui = include_str!("../../src/ui/notifications/crash.rs");
    for forbidden in [
        "track_focus",
        "focus_handle",
        ".focus(",
        "on_key_down",
        "capture_key_down",
        "capture_action",
        "modal_shell::backdrop",
        "modal_shell::frame",
        ".absolute()",
    ] {
        assert!(!ui.contains(forbidden), "崩溃通知卡不得阻断或抢焦点：{forbidden}");
    }
    // 允许用户展开查看将发送内容、忽略、关闭与发送/重试。
    for needed in [
        "查看将发送的内容",
        "收起内容",
        "忽略",
        "发送崩溃信息",
        "重试发送",
        "正在发送…",
    ] {
        assert!(ui.contains(needed), "崩溃通知卡缺少：{needed}");
    }
}
