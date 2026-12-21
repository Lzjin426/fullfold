use super::{
    CLIPBOARD_PROMPT_TTL, ClipboardPrompt, ClipboardPromptPhase, ClipboardPromptState,
    PreparingClipboardPrompt,
};
use crate::*;

fn sample_prompt(source_id: u64, fingerprint: &str, now: Instant) -> ClipboardPrompt {
    let preview = Arc::new(Image::from_bytes(ImageFormat::Png, Vec::new()));
    ClipboardPrompt::new(
        source_id,
        vec![1, 2, 3],
        fingerprint.to_string(),
        32,
        16,
        3,
        "png",
        preview,
        now,
    )
}

#[::core::prelude::v1::test]
fn same_source_is_suppressed_only_until_clipboard_changes() {
    let mut state = ClipboardPromptState::default();
    assert!(!state.is_source_suppressed(7));
    state.remember("abc".into(), 7);
    assert!(state.is_source_suppressed(7));
    assert!(!state.is_source_suppressed(8));
    state.clear_memory();
    assert!(!state.is_source_suppressed(7));
}

#[::core::prelude::v1::test]
fn active_prompt_and_preparing_candidate_suppress_duplicate_prepare() {
    let now = Instant::now();
    let mut state = ClipboardPromptState::default();
    state.prompt = Some(sample_prompt(11, "hash", now));
    assert!(state.is_source_suppressed(11));
    assert!(!state.is_source_suppressed(12));
    state.prompt = None;
    state.generation = 1;
    state.preparing = Some(PreparingClipboardPrompt {
        generation: 1,
        source_id: 12,
    });
    assert!(state.is_source_suppressed(12));
    state.cancel_preparing();
    assert!(!state.is_source_suppressed(12));
    assert_eq!(state.generation, 2);
}

#[::core::prelude::v1::test]
fn same_fingerprint_is_deduped_even_when_source_id_changes() {
    let mut state = ClipboardPromptState::default();
    state.remember("fp-same".into(), 10);
    // Windows 剪贴板序列号在重复复制同一张图后会递增：不能因此再次弹出提示。
    assert!(!state.should_present_prepared(20, "fp-same"));
    assert_eq!(state.remembered_source_id, Some(20));
    // 换成另一张图才清空旧记忆并放行。
    assert!(state.should_present_prepared(21, "fp-other"));
    assert!(state.remembered_fingerprint.is_none());
    assert!(state.remembered_source_id.is_none());
}

#[::core::prelude::v1::test]
fn timeout_dismisses_and_remembers_fingerprint() {
    let now = Instant::now();
    let mut state = ClipboardPromptState::default();
    state.on_window_active(now);
    state.prompt = Some(sample_prompt(21, "fp-21", now));
    // 未到期前仍需维持帧计时。
    assert!(state.tick(now + CLIPBOARD_PROMPT_TTL / 2));
    assert!(state.prompt.is_some());
    // 到期：收起并把指纹记为已忽略，同一张图不再重复询问。
    assert!(!state.tick(now + CLIPBOARD_PROMPT_TTL + Duration::from_millis(1)));
    assert!(state.prompt.is_none());
    assert_eq!(state.remembered_fingerprint.as_deref(), Some("fp-21"));
    assert_eq!(state.remembered_source_id, Some(21));
    assert!(state.is_source_suppressed(21));
}

#[::core::prelude::v1::test]
fn background_pauses_timeout_until_returning_to_foreground() {
    let now = Instant::now();
    let mut state = ClipboardPromptState::default();
    state.on_window_active(now);
    state.prompt = Some(sample_prompt(31, "fp-31", now));
    let half = now + CLIPBOARD_PROMPT_TTL / 2;
    state.on_window_inactive(half);
    // 失活期间即使墙钟超过 TTL 也不收起、不记指纹。
    let late = now + CLIPBOARD_PROMPT_TTL * 3;
    assert!(!state.tick(late));
    assert!(state.prompt.is_some());
    state.on_window_active(late);
    assert!(state.tick(late));
    // 回来后仍保留剩余约半程，稍后正常到期。
    let almost = late + CLIPBOARD_PROMPT_TTL / 2;
    assert!(state.prompt.is_some());
    assert!(!state.tick(almost + Duration::from_millis(100)));
    assert!(state.prompt.is_none());
}

#[::core::prelude::v1::test]
fn hover_pauses_and_resumes_without_losing_remaining_time() {
    let now = Instant::now();
    let mut state = ClipboardPromptState::default();
    state.on_window_active(now);
    state.prompt = Some(sample_prompt(41, "fp-41", now));
    let quarter = now + CLIPBOARD_PROMPT_TTL / 4;
    state.hover(true, quarter);
    let long_hover = quarter + CLIPBOARD_PROMPT_TTL * 2;
    assert!(state.prompt.as_ref().unwrap().expires_at.is_none());
    assert!(!state.tick(long_hover));
    assert!(state.prompt.is_some());
    state.hover(false, long_hover);
    assert!(state.prompt.as_ref().unwrap().expires_at.is_some());
    let remaining = state.prompt.as_ref().unwrap().remaining;
    assert!(remaining > Duration::from_secs(1));
    assert!(state.tick(long_hover + remaining / 2));
    assert!(!state.tick(long_hover + remaining + Duration::from_millis(50)));
    assert!(state.prompt.is_none());
    assert_eq!(state.remembered_fingerprint.as_deref(), Some("fp-41"));
}

#[::core::prelude::v1::test]
fn failed_and_importing_prompts_never_auto_expire() {
    let now = Instant::now();
    let mut state = ClipboardPromptState::default();
    state.on_window_active(now);
    let mut prompt = sample_prompt(51, "fp-51", now);
    prompt.phase = ClipboardPromptPhase::Importing;
    prompt.expires_at = None;
    state.prompt = Some(prompt);
    let later = now + CLIPBOARD_PROMPT_TTL * 4;
    assert!(!state.tick(later));
    assert!(state.prompt.is_some());
    state.prompt.as_mut().unwrap().phase = ClipboardPromptPhase::Failed("disk".into());
    assert!(!state.tick(later));
    assert!(state.prompt.is_some());
    assert!(state.remembered_fingerprint.is_none());
}

#[::core::prelude::v1::test]
fn candidate_read_result_requires_active_window_and_current_generation() {
    let now = Instant::now();
    let mut state = ClipboardPromptState::default();
    // 未激活窗口发起的读取结果不得被接受。
    let inactive = state.begin_candidate_read();
    assert!(!state.is_candidate_read_current(inactive));
    assert!(!state.finish_candidate_read(inactive), "后台读取回包不得落地");

    state.on_window_active(now);
    let first = state.begin_candidate_read();
    assert!(state.is_candidate_read_current(first));
    // 切走窗口会取消在途读取并推进代次：迟到回包必须丢弃。
    state.on_window_inactive(now);
    assert!(state.reading.is_none());
    assert!(!state.finish_candidate_read(first));

    // 切回前台后重新发起读取；旧代次仍被拒绝，当前代次只能消费一次。
    state.on_window_active(now);
    let second = state.begin_candidate_read();
    assert!(second > first);
    assert!(!state.finish_candidate_read(first));
    assert!(state.finish_candidate_read(second));
    assert!(state.reading.is_none());
    assert!(!state.finish_candidate_read(second));
}

#[::core::prelude::v1::test]
fn newer_activation_or_cancel_invalidates_previous_candidate_read() {
    let now = Instant::now();
    let mut state = ClipboardPromptState::default();
    state.on_window_active(now);
    let old = state.begin_candidate_read();
    // 连续激活：新读取开始即作废旧读取。
    let newer = state.begin_candidate_read();
    assert!(newer > old);
    assert!(!state.is_candidate_read_current(old));
    assert!(!state.finish_candidate_read(old));
    assert!(state.is_candidate_read_current(newer));

    // 关闭设置 / 忽略 / 换库等路径调用 cancel_preparing 或 reset：在途读取作废。
    state.cancel_preparing();
    assert!(state.reading.is_none());
    assert!(!state.finish_candidate_read(newer));
    let again = state.begin_candidate_read();
    state.reset_for_library();
    assert!(state.reading.is_none());
    assert!(!state.finish_candidate_read(again));
}

#[::core::prelude::v1::test]
fn clipboard_prompt_exclude_rect_matches_right_anchored_card_geometry() {
    let wide = crate::ui::clipboard_prompt::clipboard_prompt_exclude_rect(1200.0, false);
    assert_eq!(wide, crate::platform::webview::LogicalRect::new(764.0, 54.0, 420.0, 86.0));
    let narrow = crate::ui::clipboard_prompt::clipboard_prompt_exclude_rect(360.0, false);
    assert_eq!(narrow, crate::platform::webview::LogicalRect::new(8.0, 54.0, 336.0, 86.0));
    let failed = crate::ui::clipboard_prompt::clipboard_prompt_exclude_rect(1200.0, true);
    assert_eq!(failed.x, wide.x);
    assert_eq!(failed.w, wide.w);
    assert!(failed.h > wide.h, "失败态含错误行需更高排除矩形");
}
