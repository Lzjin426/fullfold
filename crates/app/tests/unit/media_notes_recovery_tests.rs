//! 媒体标注数据安全回归：真实 `handle_media_notes_patched` 状态机、串行队列失败恢复、
//! 切库隔离、以及真实撤销入口门禁 + 临时 Fullfold 落盘回读。
//!
//! 不启动窗口、不读取任何真实用户目录；所有图库均为隔离临时目录。

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use fullfold_core::{
    Backend, CaptureImage, CaptureKind, CapturePayload, CaptureSource, Fullfold, ImageNote, Item,
    ItemId, Patch, VideoNote,
};

use crate::bg::{Bg, Job, Msg};
use crate::app::media_notes_persist::{
    handle_media_notes_patched, undo_from_toast_media_gate, undo_last_action_media_gate,
    MediaNotesResponseHost,
};
use crate::app::exit_guard::{
    EXIT_NOTICE_KEY, ExitBlockers, ExitController, ExitDecision, ExitGate, ExitIntent,
    ExitProgress, ExitTrigger, PendingExit, is_app_quit_shortcut, termination_reply_for,
};
use crate::app::media_notes_switch::{
    library_switch_open_failed, media_notes_has_unsaved_drafts, plan_library_switch,
    take_deferred_library_switch, DeferredSwitchStep, LibrarySwitchPlan,
};
use crate::app::media_notes_undo::{
    claim_media_undo_from_keyboard, claim_media_undo_from_toast,
    confirm_restore_feedback, enqueue_media_restore_action, fail_restore_feedback,
    push_delete_undo_with_toast, restore_action_at, MediaUndoClaim,
};
use crate::bg::media_notes_ops::{
    run_media_notes_op, run_media_notes_op_with_capture,
};
use crate::state::media_notes::{MediaNoteTarget, NoteDraft, MediaNotesState};
use crate::state::video::VideoState;
use crate::state::media_notes_queue::{
    draft_save_issue, MediaNotesDraftIssue,
    MediaNotesJobOp, MediaNotesOpCapture, PendingRecovery, RestoreFeedback,
    RestoredDraftOutcome,
};
use crate::state::models::UndoAction;
use crate::ui::notifications::{NoticeAction, NoticeCenter, Tone, ToastKind};
use web_time::Instant;

use super::*;

fn png_data_uri(seed: u8) -> String {
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder};
    let pixels = [seed, 120, 200, 255].repeat(64);
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&pixels, 8, 8, ExtendedColorType::Rgba8)
        .unwrap();
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    format!("data:image/png;base64,{out}")
}

fn capture_item(backend: &Fullfold, title: &str) -> ItemId {
    let payload = CapturePayload {
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: format!("https://example.com/recovery/{title}"),
            title: title.into(),
            site: "example.com".into(),
            ..Default::default()
        },
        images: vec![CaptureImage {
            url: format!("https://example.com/recovery/{title}.png"),
            alt: "示例".into(),
            data_base64: Some(png_data_uri(title.bytes().next().unwrap_or(1))),
            role: "cover".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(
        report.accepted, 1,
        "title={title} dup={} failed={:?}",
        report.duplicates, report.failed
    );
    report.items[0].clone()
}

fn img_note(id: &str, text: &str) -> ImageNote {
    ImageNote {
        id: id.into(),
        x: 0.5,
        y: 0.5,
        text: text.into(),
        created_at: 10,
        updated_at: 0,
    }
}

fn vid_note(id: &str, at_ms: u64, text: &str) -> VideoNote {
    VideoNote {
        id: id.into(),
        video_id: "v0".into(),
        at_ms,
        text: text.into(),
        created_at: 20,
        updated_at: 0,
    }
}

fn sample_item(id: &str) -> Item {
    let backend = crate::fake::FakeBackend::new_seeded(1);
    let page = backend
        .query(&fullfold_core::Filter::default(), fullfold_core::Sort::AddedDesc, 0, 1)
        .unwrap();
    let mut item = backend.item(&page.items[0].id).unwrap();
    item.id = id.to_string();
    item.image_notes.clear();
    item.video_notes.clear();
    item
}

fn draft_for(edit_id: Option<&str>, text: &str) -> NoteDraft {
    NoteDraft {
        edit_id: edit_id.map(str::to_string),
        x: 0.25,
        y: 0.35,
        at_ms: 0,
        text: text.into(),
        created_at: 100,
        updated_at: 0,
    }
}

/// 隔离宿主：实现与真实 GPUI 入口相同的 `MediaNotesResponseHost`，用真实临时库执行后台操作。
struct TempHost {
    state: MediaNotesState,
    loaded: HashMap<ItemId, Item>,
    undo_stack: Vec<UndoAction>,
    notices: Vec<(String, String, String)>,
    undo_notices: Vec<String>,
    current_target: Option<MediaNoteTarget>,
    reopen_requests: Vec<(MediaNoteTarget, NoteDraft)>,
    dispatch_calls: usize,
    toast_center: NoticeCenter,
    open_dispatch: Vec<PathBuf>,
}

impl TempHost {
    fn new() -> Self {
        let mut state = MediaNotesState::new();
        state.reset_for_library();
        Self {
            state,
            loaded: HashMap::new(),
            undo_stack: Vec::new(),
            notices: Vec::new(),
            undo_notices: Vec::new(),
            current_target: None,
            reopen_requests: Vec::new(),
            dispatch_calls: 0,
            toast_center: NoticeCenter::new(),
            open_dispatch: Vec::new(),
        }
    }

    fn load(&mut self, item: Item) {
        self.loaded.insert(item.id.clone(), item);
    }

    fn enqueue(
        &mut self,
        item_id: ItemId,
        target: MediaNoteTarget,
        op: MediaNotesJobOp,
        recovery: PendingRecovery,
    ) -> (u64, bool) {
        self.state.enqueue_media_op(item_id, target, op, recovery)
    }

    /// 交付队首真实后台操作回包；可注入错误模拟写盘失败。
    fn deliver_front(
        &mut self,
        backend: Option<&Fullfold>,
        forced: Option<core::result::Result<Item, String>>,
    ) -> Option<(MediaNoteTarget, NoteDraft)> {
        let pending = self.state.front_pending_op()?.clone();
        let result = match forced {
            Some(result) => result,
            None => {
                let backend = backend.expect("真实执行必须提供临时库");
                match run_media_notes_op_with_capture(backend, &pending.item_id, &pending.op) {
                    Ok((item, capture)) => {
                        if let MediaNotesOpCapture::Delete(snapshot) = capture {
                            self.state.record_delete_capture(
                                pending.library_generation,
                                pending.item_id.clone(),
                                pending.target.clone(),
                                pending.request_id,
                                snapshot,
                            );
                        }
                        Ok(item)
                    }
                    Err(error) => Err(error),
                }
            }
        };
        let reopen = handle_media_notes_patched(
            self,
            pending.item_id,
            pending.library_generation,
            pending.target,
            pending.request_id,
            result,
        );
        if let Some((target, draft)) = &reopen {
            self.reopen_requests.push((target.clone(), draft.clone()));
        }
        reopen
    }

    fn request_switch(&mut self, path: PathBuf) -> LibrarySwitchPlan {
        let plan = plan_library_switch(&mut self.state, path);
        if let LibrarySwitchPlan::SendNow(path) = &plan {
            self.open_dispatch.push(path.clone());
        }
        plan
    }

    fn claim_toast_undo(&mut self, now: Instant) -> MediaUndoClaim {
        let claim = claim_media_undo_from_toast(
            &mut self.state,
            &mut self.undo_stack,
            &mut self.toast_center,
            true,
            now,
        );
        if let MediaUndoClaim::Claimed { action, feedback } = &claim
            && let Err(reason) = enqueue_media_restore_action(
                &mut self.state,
                action.clone(),
                feedback.clone(),
                true,
            )
        {
            if let UndoAction::MediaNotesRestore { library_generation, .. } = action
                && *library_generation == self.state.library_generation
            {
                restore_action_at(&mut self.undo_stack, action.clone(), feedback);
            }
            fail_restore_feedback(&mut self.state, &mut self.toast_center, feedback, now);
            self.notices.push(("media-note-restore".into(), "failed".into(), reason));
        }
        claim
    }

    fn claim_keyboard_undo(&mut self, now: Instant) -> MediaUndoClaim {
        let claim = claim_media_undo_from_keyboard(
            &mut self.state,
            &mut self.undo_stack,
            &mut self.toast_center,
            true,
            now,
        );
        if let MediaUndoClaim::Claimed { action, feedback } = &claim
            && let Err(reason) = enqueue_media_restore_action(
                &mut self.state,
                action.clone(),
                feedback.clone(),
                true,
            )
        {
            if let UndoAction::MediaNotesRestore { library_generation, .. } = action
                && *library_generation == self.state.library_generation
            {
                restore_action_at(&mut self.undo_stack, action.clone(), feedback);
            }
            fail_restore_feedback(&mut self.state, &mut self.toast_center, feedback, now);
            self.notices.push(("media-note-restore".into(), "failed".into(), reason));
        }
        claim
    }
}

impl MediaNotesResponseHost for TempHost {
    fn media_notes_state(&mut self) -> &mut MediaNotesState {
        &mut self.state
    }

    fn media_notes_current_target(&self) -> Option<MediaNoteTarget> {
        self.current_target.clone()
    }

    fn media_notes_apply_response_field(
        &mut self,
        item_id: &str,
        target: &MediaNoteTarget,
        item: &Item,
    ) {
        let Some(loaded) = self.loaded.get_mut(item_id) else {
            return;
        };
        match target {
            MediaNoteTarget::Image { .. } => loaded.image_notes = item.image_notes.clone(),
            MediaNoteTarget::Video { .. } => loaded.video_notes = item.video_notes.clone(),
        }
    }

    fn media_notes_undo_stack(&mut self) -> &mut Vec<UndoAction> {
        &mut self.undo_stack
    }

    fn media_notes_notify(&mut self, key: &str, title: String, body: String) {
        self.notices.push((key.to_string(), title, body));
    }

    fn media_notes_show_undo_notice(&mut self, msg: String) {
        self.undo_notices.push(msg);
    }

    fn media_notes_push_delete_undo(&mut self, undo: UndoAction, msg: String) {
        let now = Instant::now();
        self.undo_notices.push(msg.clone());
        push_delete_undo_with_toast(
            &mut self.state,
            &mut self.undo_stack,
            &mut self.toast_center,
            undo,
            msg,
            now,
        );
    }

    fn media_notes_restore_confirmed(&mut self, feedback: &RestoreFeedback) {
        confirm_restore_feedback(
            &mut self.state,
            &mut self.toast_center,
            feedback,
            Instant::now(),
        );
    }

    fn media_notes_restore_failed_feedback(&mut self, feedback: &RestoreFeedback) {
        fail_restore_feedback(
            &mut self.state,
            &mut self.toast_center,
            feedback,
            Instant::now(),
        );
    }

    fn media_notes_dispatch_next(&mut self) {
        self.dispatch_calls += 1;
        match take_deferred_library_switch(&mut self.state) {
            DeferredSwitchStep::Send(path) => self.open_dispatch.push(path),
            DeferredSwitchStep::Blocked(reason) => self.notices.push((
                "media-note-switch".into(),
                "blocked".into(),
                reason,
            )),
            DeferredSwitchStep::None => {}
        }
    }
}

fn assert_restore_action(action: &UndoAction) {
    assert!(matches!(action, UndoAction::MediaNotesRestore { .. }));
}

#[test]
fn draft_validation_checks_799_800_801_and_199_200_201_without_truncation() {
    let target_img = MediaNoteTarget::image("cap_limit");
    let target_vid = MediaNoteTarget::video("cap_limit", "v0");
    let mut item = sample_item("cap_limit");
    item.image_notes = (0..199)
        .map(|i| img_note(&format!("i{i}"), "旧"))
        .collect();
    item.video_notes = (0..200)
        .map(|i| vid_note(&format!("v{i}"), (i as u64 + 1) * 100, "旧"))
        .collect();

    for len in [799usize, 800usize] {
        let draft = draft_for(None, &"字".repeat(len));
        assert_eq!(draft_save_issue(&target_img, &draft, &item), None);
    }
    let over = draft_for(None, &"字".repeat(801));
    assert_eq!(
        draft_save_issue(&target_img, &over, &item),
        Some(MediaNotesDraftIssue::TooLong { count: 801 })
    );
    assert_eq!(over.text.chars().count(), 801, "校验不得截断草稿");
    assert_eq!(
        draft_save_issue(&target_img, &draft_for(None, "   "), &item),
        Some(MediaNotesDraftIssue::Empty)
    );

    // 图片 199→新增允许、200→新增阻止、编辑已有允许。
    item.image_notes.push(img_note("i199", "第 200 条"));
    let new_img = draft_for(None, "第 201 条");
    assert_eq!(
        draft_save_issue(&target_img, &new_img, &item),
        Some(MediaNotesDraftIssue::TooMany { existing: 200 })
    );
    assert_eq!(
        draft_save_issue(&target_img, &draft_for(Some("i0"), "编辑旧记录"), &item),
        None
    );
    assert_eq!(
        draft_save_issue(&target_img, &draft_for(Some("gone"), "不存在"), &item),
        Some(MediaNotesDraftIssue::MissingEdit)
    );
    // 视频 200→新增阻止、编辑已有允许。
    assert_eq!(
        draft_save_issue(&target_vid, &draft_for(None, "新增视频笔记"), &item),
        Some(MediaNotesDraftIssue::TooMany { existing: 200 })
    );
    assert_eq!(
        draft_save_issue(&target_vid, &draft_for(Some("v0"), "编辑视频笔记"), &item),
        None
    );

    // 历史超 200 条：编辑已有（清理到 <=800 字）放行，仍需把历史超 800 文字改短；新增阻止。
    let mut historical = sample_item("cap_hist");
    historical.image_notes = (0..201)
        .map(|i| {
            let text = if i == 0 { "史".repeat(900) } else { "旧".to_string() };
            img_note(&format!("h{i}"), &text)
        })
        .collect();
    assert_eq!(
        draft_save_issue(&target_img, &draft_for(None, "新输入"), &historical),
        Some(MediaNotesDraftIssue::TooMany { existing: 201 })
    );
    assert_eq!(
        draft_save_issue(&target_img, &draft_for(Some("h1"), "合理编辑"), &historical),
        None
    );
    assert_eq!(
        draft_save_issue(&target_img, &draft_for(Some("h0"), &"史".repeat(900)), &historical),
        Some(MediaNotesDraftIssue::TooLong { count: 900 })
    );
    assert_eq!(
        draft_save_issue(
            &target_img,
            &draft_for(Some("h0"), "清理到 800 以内"),
            &historical
        ),
        None
    );
}

#[test]
fn handle_media_notes_patched_double_failure_restores_a_and_b_without_overwrite() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let id_a = capture_item(&backend, "A");
    let id_b = capture_item(&backend, "B");
    let target_a = MediaNoteTarget::image(id_a.clone());
    let target_b = MediaNoteTarget::image(id_b.clone());

    let mut host = TempHost::new();
    host.load(backend.item(&id_a).unwrap());
    host.load(backend.item(&id_b).unwrap());
    host.current_target = Some(target_b.clone());
    let current_gen = host.state.library_generation;

    let draft_a = draft_for(None, "A 的完整草稿");
    let draft_b = draft_for(None, "B 的完整草稿");
    let (req_a, start_a) = host.enqueue(
        id_a.clone(),
        target_a.clone(),
        MediaNotesJobOp::Save {
            target: target_a.clone(),
            draft: draft_a.clone(),
            now: 10,
        },
        PendingRecovery::Save {
            draft: draft_a.clone(),
            reopen_editor: true,
        },
    );
    let (req_b, start_b) = host.enqueue(
        id_b.clone(),
        target_b.clone(),
        MediaNotesJobOp::Save {
            target: target_b.clone(),
            draft: draft_b.clone(),
            now: 20,
        },
        PendingRecovery::Save {
            draft: draft_b.clone(),
            reopen_editor: true,
        },
    );
    assert!(start_a && !start_b, "串行队列只允许队首立即发送");
    assert_eq!(host.state.pending_len(), 2);
    assert_eq!(host.state.front_pending_op().unwrap().request_id, req_a);
    assert_ne!(req_a, req_b);

    // 回包前绝不乐观显示未保存记录为已保存。
    assert!(host.loaded[&id_a].image_notes.is_empty());
    assert!(host.loaded[&id_b].image_notes.is_empty());

    // 连续两次失败：A、B 草稿都完整恢复，互不覆盖。
    assert!(host
        .deliver_front(Some(&backend), Some(Err("A 写入失败".into())))
        .is_none());
    assert_eq!(host.state.drafts[&target_a].text, "A 的完整草稿");
    assert!(!host.state.drafts.contains_key(&target_b));
    assert_eq!(
        host.state.front_pending_op().unwrap().request_id,
        req_b,
        "A 失败后 B 继续按队列发送"
    );
    let reopen = host.deliver_front(Some(&backend), Some(Err("B 写入失败".into())));
    assert!(reopen.is_some(), "当前目标 B 失败后应请求重开编辑器");
    assert_eq!(host.state.drafts[&target_a].text, "A 的完整草稿");
    assert_eq!(host.state.drafts[&target_b].text, "B 的完整草稿");
    assert_eq!(host.state.pending_len(), 0);
    assert!(host.undo_stack.is_empty(), "失败不得写入撤销栈");
    assert!(host.loaded[&id_a].image_notes.is_empty());
    assert!(host.loaded[&id_b].image_notes.is_empty());
    assert_eq!(host.notices.len(), 2);
    assert_eq!(host.state.library_generation, current_gen);

    // 同目标正在写另一份草稿时：失败草稿不覆盖活动草稿。
    let active = draft_for(None, "B 正在写的新草稿");
    host.state.drafts.insert(target_b.clone(), active.clone());
    let outcome = host
        .state
        .recover_failed_draft(target_b.clone(), draft_b.clone());
    assert_eq!(outcome, RestoredDraftOutcome::Deferred);
    assert_eq!(host.state.drafts[&target_b], active);
    assert_eq!(host.state.deferred_drafts.len(), 1);
    assert_eq!(host.state.deferred_drafts[0].1, draft_b);
}

#[test]
fn handle_media_notes_patched_one_failure_one_success_and_inflight_other_draft() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let id_a = capture_item(&backend, "A");
    let id_b = capture_item(&backend, "B");
    let target_a = MediaNoteTarget::image(id_a.clone());
    let target_b = MediaNoteTarget::image(id_b.clone());
    let mut host = TempHost::new();
    host.load(backend.item(&id_a).unwrap());
    host.load(backend.item(&id_b).unwrap());
    host.current_target = Some(target_b.clone());

    let draft_a = draft_for(None, "A 稍后重试");
    let draft_b = draft_for(None, "B 直接成功");
    host.enqueue(
        id_a.clone(),
        target_a.clone(),
        MediaNotesJobOp::Save {
            target: target_a.clone(),
            draft: draft_a.clone(),
            now: 10,
        },
        PendingRecovery::Save {
            draft: draft_a.clone(),
            reopen_editor: true,
        },
    );
    host.enqueue(
        id_b.clone(),
        target_b.clone(),
        MediaNotesJobOp::Save {
            target: target_b.clone(),
            draft: draft_b.clone(),
            now: 20,
        },
        PendingRecovery::Save {
            draft: draft_b.clone(),
            reopen_editor: true,
        },
    );

    // A 失败：草稿恢复；B 成功：真实落盘并回填加载条目，不挤掉 A 的失败草稿。
    host.deliver_front(Some(&backend), Some(Err("模拟 A 失败".into())));
    assert_eq!(host.state.drafts[&target_a].text, "A 稍后重试");
    host.deliver_front(Some(&backend), None);
    assert_eq!(host.state.pending_len(), 0);
    assert_eq!(host.state.drafts[&target_a].text, "A 稍后重试");
    assert!(!host.state.drafts.contains_key(&target_b));
    assert_eq!(host.loaded[&id_b].image_notes.len(), 1);
    assert_eq!(host.loaded[&id_b].image_notes[0].text, "B 直接成功");
    assert_eq!(backend.item(&id_b).unwrap().image_notes[0].text, "B 直接成功");
    assert!(host.loaded[&id_a].image_notes.is_empty());

    // 用户在 A 仍在途时继续写 B 的新草稿：A 回包只更新所属媒体字段，不碰 B 草稿。
    let active_b = draft_for(None, "用户正在写的 B 草稿");
    host.state.drafts.insert(target_b.clone(), active_b.clone());
    let retry_draft = host.state.drafts.remove(&target_a).unwrap();
    host.enqueue(
        id_a.clone(),
        target_a.clone(),
        MediaNotesJobOp::Save {
            target: target_a.clone(),
            draft: retry_draft.clone(),
            now: 30,
        },
        PendingRecovery::Save {
            draft: retry_draft,
            reopen_editor: true,
        },
    );
    host.deliver_front(Some(&backend), None);
    assert_eq!(host.loaded[&id_a].image_notes.len(), 1);
    assert_eq!(host.loaded[&id_a].image_notes[0].text, "A 稍后重试");
    assert_eq!(host.state.drafts[&target_b], active_b, "在途回包不得覆盖另一条草稿");
    assert_eq!(host.loaded[&id_b].image_notes[0].text, "B 直接成功");
    // 重试成功不产生重复记录。
    assert_eq!(backend.item(&id_a).unwrap().image_notes.len(), 1);
    assert_eq!(backend.item(&id_b).unwrap().image_notes.len(), 1);
}

#[test]
fn handle_media_notes_patched_ignores_out_of_order_and_old_library_responses() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let id = capture_item(&backend, "同 ID");
    let target = MediaNoteTarget::image(id.clone());
    let mut host = TempHost::new();
    let before = backend.item(&id).unwrap();
    host.load(before.clone());
    host.current_target = Some(MediaNoteTarget::image("other"));

    let draft_a = draft_for(None, "第一笔");
    let draft_b = draft_for(None, "第二笔");
    let (req_a, _) = host.enqueue(
        id.clone(),
        target.clone(),
        MediaNotesJobOp::Save {
            target: target.clone(),
            draft: draft_a.clone(),
            now: 1,
        },
        PendingRecovery::Save {
            draft: draft_a.clone(),
            reopen_editor: true,
        },
    );
    let (req_b, _) = host.enqueue(
        id.clone(),
        target.clone(),
        MediaNotesJobOp::Save {
            target: target.clone(),
            draft: draft_b.clone(),
            now: 2,
        },
        PendingRecovery::Save {
            draft: draft_b,
            reopen_editor: true,
        },
    );
    let mut forged = before.clone();
    forged.image_notes = vec![img_note("forged", "伪造回包")];

    // 非队首（B 先回）忽略：不应用、不出队、不动草稿。
    let current_generation = host.state.library_generation;
    let reopen = handle_media_notes_patched(
        &mut host,
        id.clone(),
        current_generation,
        target.clone(),
        req_b,
        Ok(forged.clone()),
    );
    assert!(reopen.is_none());
    assert_eq!(host.state.pending_len(), 2);
    assert!(host.loaded[&id].image_notes.is_empty());
    assert_eq!(host.dispatch_calls, 0);

    // 目标不匹配忽略。
    let reopen = handle_media_notes_patched(
        &mut host,
        id.clone(),
        current_generation,
        MediaNoteTarget::image("different"),
        req_a,
        Ok(forged.clone()),
    );
    assert!(reopen.is_none());
    assert_eq!(host.state.pending_len(), 2);
    assert!(host.loaded[&id].image_notes.is_empty());

    // 切库：队列清空、代次递增、请求号单调；旧库同 ID 回包迟到不得串进新库。
    let old_gen = host.state.library_generation;
    host.state.reset_for_library();
    assert_eq!(host.state.library_generation, old_gen + 1);
    assert_eq!(host.state.pending_len(), 0);
    assert!(host.state.drafts.is_empty());
    let new_draft = draft_for(None, "新库同 ID 草稿");
    let (new_req, _) = host.enqueue(
        id.clone(),
        target.clone(),
        MediaNotesJobOp::Save {
            target: target.clone(),
            draft: new_draft.clone(),
            now: 3,
        },
        PendingRecovery::Save {
            draft: new_draft,
            reopen_editor: true,
        },
    );
    assert!(new_req > req_b, "请求号必须跨库单调，避免撞号");
    let mut old_response = before.clone();
    old_response.image_notes = vec![img_note("old", "旧库回包")];
    let _ = handle_media_notes_patched(
        &mut host,
        id.clone(),
        old_gen,
        target.clone(),
        req_a,
        Ok(old_response.clone()),
    );
    let _ = handle_media_notes_patched(
        &mut host,
        id.clone(),
        old_gen,
        target.clone(),
        new_req,
        Ok(old_response),
    );
    assert_eq!(host.state.pending_len(), 1);
    assert_eq!(host.state.front_pending_op().unwrap().request_id, new_req);
    assert!(host.loaded[&id].image_notes.is_empty(), "旧库迟到回包绝不改新库显示");
    assert!(host.notices.is_empty());
}

fn reopen_disk(root: &std::path::Path) -> Fullfold {
    Fullfold::open(root).unwrap()
}

#[test]
fn undo_entries_restore_authoritative_disk_after_switch_and_inflight_saves() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("lib");
    let backend = Fullfold::open(&root).unwrap();
    let id_a = capture_item(&backend, "A");
    let id_b = capture_item(&backend, "B");
    let seeded = backend
        .patch(
            &id_a,
            &Patch {
                image_notes: Some(vec![
                    img_note("i1", "图一"),
                    img_note("i2", "图二"),
                    img_note("i3", "图三"),
                ]),
                video_notes: Some(vec![
                    vid_note("vn1", 1_000, "视频一"),
                    vid_note("vn2", 2_000, "视频二"),
                ]),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(seeded.image_notes.len(), 3);

    let mut host = TempHost::new();
    host.state.reset_for_library();
    let generation = host.state.library_generation;
    let target_img_a = MediaNoteTarget::image(id_a.clone());
    let target_video_a = MediaNoteTarget::video(id_a.clone(), "v0");
    // 已切到 B，A 完全未加载：模拟独立复核指出的空快照场景。
    host.load(backend.item(&id_b).unwrap());
    host.current_target = Some(MediaNoteTarget::image(id_b.clone()));

    // 1) 删除 A 的图片 i2（真实后台落盘并进入撤销栈）。
    host.enqueue(
        id_a.clone(),
        target_img_a.clone(),
        MediaNotesJobOp::Delete {
            target: target_img_a.clone(),
            note_id: "i2".into(),
        },
        PendingRecovery::Delete {
            restore_draft: None,
        },
    );
    host.deliver_front(Some(&backend), None);
    assert_eq!(host.undo_stack.len(), 1);
    assert_restore_action(&host.undo_stack[0]);
    assert_eq!(host.undo_notices.last().unwrap(), "已删除");
    let after_delete = backend.item(&id_a).unwrap();
    assert_eq!(
        after_delete.image_notes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
        vec!["i1", "i3"]
    );

    // 2) 切到 B 后，在 A 上排队两笔尚未回包的保存（编辑 i3 + 新增 i4），随后点 Toast 撤销。
    let edit_i3 = draft_for(Some("i3"), "图三后来改");
    let new_i4 = draft_for(None, "后来新增");
    host.enqueue(
        id_a.clone(),
        target_img_a.clone(),
        MediaNotesJobOp::Save {
            target: target_img_a.clone(),
            draft: edit_i3.clone(),
            now: 100,
        },
        PendingRecovery::Save {
            draft: edit_i3,
            reopen_editor: true,
        },
    );
    host.enqueue(
        id_a.clone(),
        target_img_a.clone(),
        MediaNotesJobOp::Save {
            target: target_img_a.clone(),
            draft: new_i4.clone(),
            now: 101,
        },
        PendingRecovery::Save {
            draft: new_i4,
            reopen_editor: true,
        },
    );
    let popped = undo_from_toast_media_gate(
        &mut host.undo_stack,
        host.state.library_generation,
        true,
    )
    .expect("当前库代次与目标安全，应允许撤销")
    .expect("栈顶媒体标注撤销应出栈");
    assert!(host.undo_stack.is_empty());
    let UndoAction::MediaNotesRestore {
        library_generation,
        item_id,
        target,
        image_note,
        video_note,
    } = popped.clone()
    else {
        panic!("应为媒体标注撤销");
    };
    assert_eq!(library_generation, generation);
    assert_eq!(item_id, id_a);
    assert_eq!(target, target_img_a);
    host.enqueue(
        item_id,
        target.clone(),
        MediaNotesJobOp::Restore {
            target,
            image_note,
            video_note,
        },
        PendingRecovery::Restore { action: popped },
    );
    assert_eq!(host.state.pending_len(), 3, "在途保存与恢复严格串行排队");
    // 恢复真正落盘前，A 未被加载也不显示假数据；B 保持原样。
    assert_eq!(host.loaded[&id_b].image_notes.len(), 0);
    for _ in 0..3 {
        host.deliver_front(Some(&backend), None);
    }
    assert_eq!(host.state.pending_len(), 0);
    assert!(host.undo_stack.is_empty());
    let after_restore = backend.item(&id_a).unwrap();
    let image_ids: Vec<_> = after_restore
        .image_notes
        .iter()
        .map(|n| n.id.as_str())
        .collect();
    assert_eq!(image_ids.len(), 4);
    assert_eq!(&image_ids[..3], &["i1", "i2", "i3"], "只恢复被删 ID 并保留后来的编辑与新增");
    assert_eq!(after_restore.image_notes[1].text, "图二");
    assert_eq!(after_restore.image_notes[2].text, "图三后来改");
    assert_eq!(after_restore.image_notes[3].text, "后来新增");

    // 3) 视频笔记：同样删一条、切 B、在途保存后经 Cmd/Ctrl+Z 真实门禁撤销。
    host.enqueue(
        id_a.clone(),
        target_video_a.clone(),
        MediaNotesJobOp::Delete {
            target: target_video_a.clone(),
            note_id: "vn1".into(),
        },
        PendingRecovery::Delete {
            restore_draft: None,
        },
    );
    host.deliver_front(Some(&backend), None);
    assert_eq!(host.undo_stack.len(), 1);
    assert_eq!(host.undo_notices.len(), 2);

    let edit_vn2 = NoteDraft {
        at_ms: 2_000,
        ..draft_for(Some("vn2"), "视频二后来改")
    };
    let new_vn3 = NoteDraft {
        at_ms: 3_000,
        ..draft_for(None, "视频三新增")
    };
    host.enqueue(
        id_a.clone(),
        target_video_a.clone(),
        MediaNotesJobOp::Save {
            target: target_video_a.clone(),
            draft: edit_vn2.clone(),
            now: 200,
        },
        PendingRecovery::Save {
            draft: edit_vn2,
            reopen_editor: true,
        },
    );
    host.enqueue(
        id_a.clone(),
        target_video_a.clone(),
        MediaNotesJobOp::Save {
            target: target_video_a.clone(),
            draft: new_vn3.clone(),
            now: 201,
        },
        PendingRecovery::Save {
            draft: new_vn3,
            reopen_editor: true,
        },
    );
    let popped = undo_last_action_media_gate(
        &mut host.undo_stack,
        host.state.library_generation,
        true,
    )
    .expect("Cmd/Ctrl+Z 应通过同一库代次/目标校验")
    .expect("栈顶视频撤销应出栈");
    assert!(host.undo_stack.is_empty());
    let UndoAction::MediaNotesRestore {
        library_generation,
        item_id,
        target,
        image_note,
        video_note,
    } = popped.clone()
    else {
        panic!("应为视频媒体标注撤销");
    };
    assert_eq!(library_generation, generation);
    assert_eq!(target, target_video_a);
    host.enqueue(
        item_id,
        target.clone(),
        MediaNotesJobOp::Restore {
            target,
            image_note,
            video_note,
        },
        PendingRecovery::Restore { action: popped.clone() },
    );
    for _ in 0..3 {
        host.deliver_front(Some(&backend), None);
    }
    let after_video = backend.item(&id_a).unwrap();
    let video_ids: Vec<_> = after_video
        .video_notes
        .iter()
        .map(|n| n.id.as_str())
        .collect();
    assert_eq!(video_ids.len(), 3);
    assert_eq!(&video_ids[..2], &["vn1", "vn2"]);
    assert_eq!(after_video.video_notes[0].at_ms, 1_000);
    assert_eq!(after_video.video_notes[1].text, "视频二后来改");
    assert_eq!(after_video.video_notes[2].text, "视频三新增");
    assert_eq!(
        after_video.image_notes.len(),
        4,
        "视频撤销不得碰图片标注"
    );
    assert_eq!(after_video.image_notes[1].id, "i2");

    // 4) 重复撤销同一条记录：权威最新列表已有同 ID，幂等不重复不覆盖。
    let duplicate = run_media_notes_op(
        &backend,
        &id_a,
        &MediaNotesJobOp::Restore {
            target: target_video_a.clone(),
            image_note: None,
            video_note: Some((0, vid_note("vn1", 1_000, "视频一"))),
        },
    )
    .unwrap();
    assert_eq!(duplicate.video_notes.len(), 3);
    assert_eq!(
        duplicate.video_notes.iter().filter(|n| n.id == "vn1").count(),
        1
    );

    // 5) 恢复落盘失败：撤销项回栈可重试；预检不通过的撤销项保留栈顶且拒绝写盘。
    host.undo_stack.clear();
    let retry_action = popped;
    host.enqueue(
        id_a.clone(),
        target_video_a.clone(),
        MediaNotesJobOp::Restore {
            target: target_video_a.clone(),
            image_note: None,
            video_note: Some((0, vid_note("vn1", 1_000, "视频一"))),
        },
        PendingRecovery::Restore {
            action: retry_action.clone(),
        },
    );
    host.deliver_front(Some(&backend), Some(Err("模拟恢复写盘失败".into())));
    assert_eq!(host.undo_stack.len(), 1, "失败必须把可重试撤销放回栈顶");
    assert_restore_action(&host.undo_stack[0]);
    let popped = undo_last_action_media_gate(
        &mut host.undo_stack,
        host.state.library_generation,
        true,
    )
    .unwrap()
    .expect("重试撤销必须能再次出栈");
    assert!(host.undo_stack.is_empty());
    let UndoAction::MediaNotesRestore {
        image_note: restored_image,
        video_note: restored_video,
        ..
    } = popped
    else {
        panic!("应为媒体标注撤销");
    };
    host.enqueue(
        id_a.clone(),
        target_video_a.clone(),
        MediaNotesJobOp::Restore {
            target: target_video_a.clone(),
            image_note: restored_image,
            video_note: restored_video,
        },
        PendingRecovery::Restore {
            action: retry_action,
        },
    );
    host.deliver_front(Some(&backend), None);
    assert_eq!(backend.item(&id_a).unwrap().video_notes.len(), 3);

    let disk_before_reject = backend.item(&id_a).unwrap();
    let wrong_target_action = UndoAction::MediaNotesRestore {
        library_generation: generation + 1,
        item_id: id_a.clone(),
        target: target_img_a.clone(),
        image_note: Some((0, img_note("ghost", "不应写入"))),
        video_note: None,
    };
    host.undo_stack.push(wrong_target_action.clone());
    assert!(undo_from_toast_media_gate(
        &mut host.undo_stack,
        host.state.library_generation,
        true
    )
    .is_err());
    assert_eq!(host.undo_stack.len(), 1, "库代次不符时保留栈顶可重试");
    assert!(undo_last_action_media_gate(
        &mut host.undo_stack,
        host.state.library_generation,
        false
    )
    .is_err());
    assert_eq!(host.undo_stack.len(), 1, "资料库未打开时保留栈顶");
    host.undo_stack.clear();
    host.undo_stack.push(UndoAction::MediaNotesRestore {
        library_generation: generation,
        item_id: id_a.clone(),
        target: MediaNoteTarget::video(id_a.clone(), "v0"),
        image_note: Some((0, img_note("ghost2", "错目标"))),
        video_note: None,
    });
    assert!(undo_from_toast_media_gate(
        &mut host.undo_stack,
        host.state.library_generation,
        true
    )
    .is_err());
    assert_eq!(host.undo_stack.len(), 1);
    let disk_after_reject = backend.item(&id_a).unwrap();
    assert_eq!(disk_after_reject.image_notes, disk_before_reject.image_notes);
    assert_eq!(disk_after_reject.video_notes, disk_before_reject.video_notes);

    // 最终关闭并用全新的 Fullfold 实例从 item.json 回读（落盘证据）。
    drop(host);
    drop(backend);
    let reopened = reopen_disk(&root);
    let final_item = reopened.item(&id_a).unwrap();
    let final_images: Vec<_> = final_item
        .image_notes
        .iter()
        .map(|n| n.id.as_str())
        .collect();
    assert_eq!(final_images.len(), 4);
    assert_eq!(&final_images[..3], &["i1", "i2", "i3"]);
    let final_videos: Vec<_> = final_item
        .video_notes
        .iter()
        .map(|n| n.id.as_str())
        .collect();
    assert_eq!(final_videos.len(), 3);
    assert_eq!(&final_videos[..2], &["vn1", "vn2"]);
    assert_eq!(final_item.image_notes[2].text, "图三后来改");
    assert_eq!(final_item.video_notes[1].text, "视频二后来改");
}

#[test]
fn patch_media_notes_job_round_trips_generation_target_request_id() {
    use crate::state::media_notes::{MediaNoteTarget, NoteDraft};
    use crate::state::media_notes_queue::MediaNotesJobOp;
    let bg = Bg::start();
    let wait = |check: &mut dyn FnMut(&Msg) -> bool| -> Msg {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            while let Ok(msg) = bg.rx.try_recv() {
                if check(&msg) {
                    return msg;
                }
            }
            assert!(std::time::Instant::now() < deadline, "等待后台回包超时");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    bg.send(Job::SetFake);
    wait(&mut |msg| matches!(msg, Msg::Opened(Ok(_))));
    bg.send(Job::Query {
        generation: 1,
        filter: fullfold_core::Filter::default(),
        sort: fullfold_core::Sort::AddedDesc,
    });
    let id = match wait(&mut |msg| matches!(msg, Msg::Query { .. })) {
        Msg::Query { page, .. } => page.unwrap().items[0].id.clone(),
        _ => unreachable!(),
    };
    let image_target = MediaNoteTarget::image(id.clone());
    let image_draft = NoteDraft {
        edit_id: None,
        x: 2.0,
        y: -1.0,
        at_ms: 0,
        text: "  后台标注  ".into(),
        created_at: 1,
        updated_at: 0,
    };
    bg.send(Job::PatchMediaNotes {
        id: id.clone(),
        library_gen: 1,
        target: image_target.clone(),
        request_id: 42,
        op: MediaNotesJobOp::Save {
            target: image_target.clone(),
            draft: image_draft,
            now: 100,
        },
    });
    match wait(&mut |msg| matches!(msg, Msg::MediaNotesPatched { request_id: 42, .. })) {
        Msg::MediaNotesPatched {
            id: got_id,
            library_gen,
            target,
            request_id,
            result,
        } => {
            assert_eq!(got_id, id);
            assert_eq!(library_gen, 1);
            assert_eq!(target, image_target);
            assert_eq!(request_id, 42);
            let item = result.unwrap();
            assert_eq!(item.image_notes.len(), 1);
            assert_eq!(item.image_notes[0].text, "后台标注");
            assert_eq!((item.image_notes[0].x, item.image_notes[0].y), (0.99, 0.01));
        }
        _ => unreachable!(),
    }
    // 旧库代次请求不得写入当前库。
    let video_target = MediaNoteTarget::video(id.clone(), "v0");
    bg.send(Job::PatchMediaNotes {
        id: id.clone(),
        library_gen: 0,
        target: video_target.clone(),
        request_id: 43,
        op: MediaNotesJobOp::Save {
            target: video_target.clone(),
            draft: NoteDraft {
                edit_id: None,
                x: 0.0,
                y: 0.0,
                at_ms: 800,
                text: "旧库请求".into(),
                created_at: 2,
                updated_at: 0,
            },
            now: 200,
        },
    });
    match wait(&mut |msg| matches!(msg, Msg::MediaNotesPatched { request_id: 43, .. })) {
        Msg::MediaNotesPatched { result, .. } => {
            assert!(result.is_err(), "旧库代次请求必须被拒绝");
        }
        _ => unreachable!(),
    }
    // 当前库代次的视频保存成功且归入默认 v0。
    bg.send(Job::PatchMediaNotes {
        id: id.clone(),
        library_gen: 1,
        target: video_target.clone(),
        request_id: 44,
        op: MediaNotesJobOp::Save {
            target: video_target.clone(),
            draft: NoteDraft {
                edit_id: None,
                x: 0.0,
                y: 0.0,
                at_ms: 800,
                text: "视频笔记".into(),
                created_at: 2,
                updated_at: 0,
            },
            now: 200,
        },
    });
    match wait(&mut |msg| matches!(msg, Msg::MediaNotesPatched { request_id: 44, .. })) {
        Msg::MediaNotesPatched { result, .. } => {
            let item = result.unwrap();
            assert_eq!(item.video_notes.len(), 1);
            assert_eq!(item.video_notes[0].video_id, "v0");
        }
        _ => unreachable!(),
    }
}



#[test]
fn authoritative_worker_undo_restores_over_limit_history_and_later_edits() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let id = capture_item(&backend, "历史超限");
    let huge = "史".repeat(900);
    let mut seed_images: Vec<ImageNote> = (0..205)
        .map(|i| img_note(&format!("h{i}"), &format!("历史 {i}")))
        .collect();
    seed_images[2].text = huge.clone();
    let restored_ids = seed_images.iter().map(|n| n.id.clone()).collect::<Vec<_>>();
    let mut seed_videos: Vec<VideoNote> = (0..205)
        .map(|i| vid_note(&format!("hv{i}"), (i as u64 + 1) * 100, "历史视频"))
        .collect();
    seed_videos[0].text = huge.clone();
    backend
        .patch(
            &id,
            &Patch {
                image_notes: Some(seed_images.clone()),
                video_notes: Some(seed_videos.clone()),
                restored_image_note_ids: restored_ids,
                restored_video_note_ids: seed_videos.iter().map(|n| n.id.clone()).collect(),
                ..Default::default()
            },
        )
        .unwrap();
    let target = MediaNoteTarget::image(id.clone());
    // 删除历史超限记录（清理允许）。
    let deleted = run_media_notes_op(
        &backend,
        &id,
        &MediaNotesJobOp::Delete {
            target: target.clone(),
            note_id: "h2".into(),
        },
    )
    .unwrap();
    assert_eq!(deleted.image_notes.len(), 204);
    // 撤销恢复：900 字/205 条全部原样恢复，不截断、不挤掉旧记录。
    let restored = run_media_notes_op(
        &backend,
        &id,
        &MediaNotesJobOp::Restore {
            target: target.clone(),
            image_note: Some((2, seed_images[2].clone())),
            video_note: None,
        },
    )
    .unwrap();
    assert_eq!(restored.image_notes, seed_images);
    assert_eq!(restored.image_notes[2].text.chars().count(), 900);
    assert_eq!(restored.video_notes, seed_videos);

    // 200 条边界：删除→新增占满→撤销仍保留后来新增与原记录（201 条，不挤掉任何一方）。
    let id_boundary = capture_item(&backend, "边界");
    let target_boundary = MediaNoteTarget::image(id_boundary.clone());
    let boundary_seed: Vec<ImageNote> = (0..200)
        .map(|i| img_note(&format!("b{i}"), &format!("旧 {i}")))
        .collect();
    backend
        .patch(
            &id_boundary,
            &Patch {
                image_notes: Some(boundary_seed.clone()),
                restored_image_note_ids: boundary_seed.iter().map(|n| n.id.clone()).collect(),
                ..Default::default()
            },
        )
        .unwrap();
    run_media_notes_op(
        &backend,
        &id_boundary,
        &MediaNotesJobOp::Delete {
            target: target_boundary.clone(),
            note_id: "b7".into(),
        },
    )
    .unwrap();
    let new_draft = draft_for(None, "删除后新增");
    run_media_notes_op(
        &backend,
        &id_boundary,
        &MediaNotesJobOp::Save {
            target: target_boundary.clone(),
            draft: new_draft,
            now: 99,
        },
    )
    .unwrap();
    let undo = run_media_notes_op(
        &backend,
        &id_boundary,
        &MediaNotesJobOp::Restore {
            target: target_boundary,
            image_note: Some((7, boundary_seed[7].clone())),
            video_note: None,
        },
    )
    .unwrap();
    assert_eq!(undo.image_notes.len(), 201);
    assert_eq!(undo.image_notes[7], boundary_seed[7]);
    assert!(undo.image_notes.iter().any(|n| n.text == "删除后新增"));
    assert!(undo.image_notes.iter().any(|n| n.id == "b199"));
    assert_eq!(undo.image_notes.iter().filter(|n| n.id == "b7").count(), 1);
}


#[test]
fn pause_capture_ack_ignores_old_progress_requests_timeout_and_accepts_zero() {
    let target = MediaNoteTarget::video("cap_video", "v0");
    let other_target = MediaNoteTarget::video("cap_video", "v1");
    let mut state = MediaNotesState::new();
    state.reset_for_library();
    let generation = state.library_generation;
    state.pending_pen_capture = Some(PendingPenCapture {
        target: target.clone(),
        library_generation: generation,
        capture_id: 50,
    });
    // 旧请求号 / 旧目标 / 负秒不消费挂起项。
    assert_eq!(
        state.accept_video_pause_ack(&target, 49, 1.0, true),
        None
    );
    assert_eq!(
        state.accept_video_pause_ack(&other_target, 50, 1.0, true),
        None
    );
    assert_eq!(state.accept_video_pause_ack(&target, 50, -1.0, true), None);
    assert!(state.pending_pen_capture.is_some());
    // 只有当前上下文且匹配的专用 ACK 才消费，真实 0 秒合法返回 0。
    assert_eq!(state.accept_video_pause_ack(&target, 50, 0.0, true), Some(0));
    assert!(state.pending_pen_capture.is_none());

    // 超时：旧请求不能清掉新请求；匹配项只清一次。
    state.pending_pen_capture = Some(PendingPenCapture {
        target: target.clone(),
        library_generation: generation,
        capture_id: 51,
    });
    assert!(!state.expire_video_pause_capture(&target, 50));
    assert!(state.pending_pen_capture.is_some());
    assert!(state.expire_video_pause_capture(&target, 51));
    assert!(state.pending_pen_capture.is_none());
    assert!(!state.expire_video_pause_capture(&target, 51));

    // 切上下文/切库后迟到 ACK：不得打开草稿（上下文不符返回 None），切库清空挂起。
    state.pending_pen_capture = Some(PendingPenCapture {
        target: target.clone(),
        library_generation: generation,
        capture_id: 52,
    });
    assert_eq!(state.accept_video_pause_ack(&target, 52, 2.0, false), None);
    assert!(state.pending_pen_capture.is_none());
    state.pending_pen_capture = Some(PendingPenCapture {
        target: target.clone(),
        library_generation: generation,
        capture_id: 53,
    });
    state.reset_for_library();
    assert!(state.pending_pen_capture.is_none());
    assert_eq!(state.accept_video_pause_ack(&target, 53, 0.0, true), None);

    // SnapshotHost 未 Ready / 失败时给出明确错误且拒绝下发捕获命令。
    let host = crate::snapshot_webview::SnapshotHost::new();
    assert!(host.video_ready_for_mount("cap_video", "v0").is_err());
    assert!(!host.request_pause_capture(1));
    assert!(host.request_pause_capture(0) == false);
}

struct FakeVideoLive {
    evals: Rc<RefCell<Vec<String>>>,
    loads: Rc<RefCell<Vec<String>>>,
}

impl crate::snapshot_webview::NativeWebView for FakeVideoLive {
    fn set_rect(&self, _origin: (f64, f64), _size: (f64, f64), _scale: f32) -> Result<(), String> {
        Ok(())
    }
    fn set_clip_rects(&self, _rects: Option<&[(i32, i32, u32, u32)]>) -> Result<(), String> {
        Ok(())
    }
    fn set_visible(&self, _visible: bool) -> Result<(), String> {
        Ok(())
    }
    fn focus_parent(&self) -> Result<(), String> {
        Ok(())
    }
    fn focus_webview(&self) -> Result<(), String> {
        Ok(())
    }
    fn load(&self, url: &str) -> Result<(), String> {
        self.loads.borrow_mut().push(url.to_string());
        Ok(())
    }
    fn eval(&self, js: &str) -> Result<(), String> {
        self.evals.borrow_mut().push(js.to_string());
        Ok(())
    }
    fn capture_snapshot(
        &self,
    ) -> Option<(
        async_channel::Sender<crate::snapshot_webview::FreezeOutcome>,
        async_channel::Receiver<crate::snapshot_webview::FreezeOutcome>,
    )> {
        None
    }
}

fn seed_three_notes(backend: &Fullfold, id: &ItemId) {
    backend
        .patch(
            id,
            &Patch {
                image_notes: Some(vec![
                    img_note("i1", "图一"),
                    img_note("i2", "图二"),
                    img_note("i3", "图三"),
                ]),
                video_notes: Some(vec![
                    vid_note("vn1", 1_000, "视频一"),
                    vid_note("vn2", 2_000, "视频二"),
                    vid_note("vn3", 3_000, "视频三"),
                ]),
                ..Default::default()
            },
        )
        .unwrap();
}

fn undo_parts(
    action: &UndoAction,
) -> (
    u64,
    String,
    MediaNoteTarget,
    Option<(usize, ImageNote)>,
    Option<(usize, VideoNote)>,
) {
    match action {
        UndoAction::MediaNotesRestore {
            library_generation,
            item_id,
            target,
            image_note,
            video_note,
        } => (
            *library_generation,
            item_id.clone(),
            target.clone(),
            image_note.clone(),
            video_note.clone(),
        ),
        _ => panic!("expected media note restore action"),
    }
}

#[test]
fn save_then_delete_undo_uses_background_authoritative_latest_note_and_position() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let id = capture_item(&backend, "权威撤销");
    seed_three_notes(&backend, &id);
    let img_target = MediaNoteTarget::image(id.clone());
    let vid_target = MediaNoteTarget::video(id.clone(), "v0");
    let mut host = TempHost::new();
    host.load(backend.item(&id).unwrap());
    host.current_target = Some(img_target.clone());

    let img_draft = NoteDraft {
        x: 0.77,
        y: 0.88,
        ..draft_for(Some("i2"), "图片最新 T1")
    };
    let vid_draft = NoteDraft {
        at_ms: 2_500,
        ..draft_for(Some("vn2"), "视频最新 T1")
    };
    host.enqueue(
        id.clone(),
        img_target.clone(),
        MediaNotesJobOp::Save {
            target: img_target.clone(),
            draft: img_draft.clone(),
            now: 100,
        },
        PendingRecovery::Save {
            draft: img_draft,
            reopen_editor: true,
        },
    );
    host.enqueue(
        id.clone(),
        img_target.clone(),
        MediaNotesJobOp::Delete {
            target: img_target.clone(),
            note_id: "i2".into(),
        },
        PendingRecovery::Delete {
            restore_draft: None,
        },
    );
    host.enqueue(
        id.clone(),
        vid_target.clone(),
        MediaNotesJobOp::Save {
            target: vid_target.clone(),
            draft: vid_draft.clone(),
            now: 200,
        },
        PendingRecovery::Save {
            draft: vid_draft,
            reopen_editor: true,
        },
    );
    host.enqueue(
        id.clone(),
        vid_target.clone(),
        MediaNotesJobOp::Delete {
            target: vid_target.clone(),
            note_id: "vn2".into(),
        },
        PendingRecovery::Delete {
            restore_draft: None,
        },
    );
    assert_eq!(host.state.pending_len(), 4);
    for _ in 0..4 {
        assert!(host.deliver_front(Some(&backend), None).is_none());
    }
    assert_eq!(host.state.pending_len(), 0);
    assert_eq!(host.undo_stack.len(), 2);

    // 同 ID 编辑后立刻删除：撤销项必须来自后台实际删除前的 T1（含坐标/视频时间与原位置）。
    let (_, item_id, target, image_note, _) = undo_parts(&host.undo_stack[0]);
    assert_eq!(item_id, id);
    assert_eq!(target, img_target);
    let (index, note) = image_note.expect("图片撤销应携带权威记录");
    assert_eq!(index, 1);
    assert_eq!(note.id, "i2");
    assert_eq!(note.text, "图片最新 T1");
    assert_eq!((note.x, note.y), (0.77, 0.88));

    let (_, _, target, _, video_note) = undo_parts(&host.undo_stack[1]);
    assert_eq!(target, vid_target);
    let (index, note) = video_note.expect("视频撤销应携带权威记录");
    assert_eq!(index, 1);
    assert_eq!(note.id, "vn2");
    assert_eq!(note.at_ms, 2_500);
    assert_eq!(note.text, "视频最新 T1");

    let after_delete = backend.item(&id).unwrap();
    assert_eq!(
        after_delete.image_notes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
        vec!["i1", "i3"]
    );
    assert_eq!(
        after_delete.video_notes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
        vec!["vn1", "vn3"]
    );

    // 真实撤销入口（键盘）：冻结只发请求，真正落盘前不报成功。
    let claim = host.claim_keyboard_undo(Instant::now());
    assert!(matches!(claim, MediaUndoClaim::Claimed { .. }));
    assert_eq!(host.state.pending_len(), 1);
    assert!(host.toast_center.toast.as_ref().unwrap().undo_pending);
    assert_ne!(host.toast_center.toast.as_ref().unwrap().text, "已恢复");
    host.deliver_front(Some(&backend), None);
    let restored = backend.item(&id).unwrap();
    assert_eq!(
        restored.video_notes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
        vec!["vn1", "vn2", "vn3"]
    );
    assert_eq!(restored.video_notes[1].at_ms, 2_500);
    assert_eq!(restored.video_notes[1].text, "视频最新 T1");
    assert_eq!(host.toast_center.toast.as_ref().unwrap().kind, ToastKind::Resolved);
    assert_eq!(host.toast_center.toast.as_ref().unwrap().text, "已恢复");

    // 再撤销图片：顺序与最新坐标都按权威记录恢复。
    let claim = host.claim_keyboard_undo(Instant::now());
    assert!(matches!(claim, MediaUndoClaim::Claimed { .. }));
    host.deliver_front(Some(&backend), None);
    let restored = backend.item(&id).unwrap();
    assert_eq!(
        restored.image_notes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
        vec!["i1", "i2", "i3"]
    );
    assert_eq!(restored.image_notes[1].text, "图片最新 T1");
    assert_eq!((restored.image_notes[1].x, restored.image_notes[1].y), (0.77, 0.88));
    assert_eq!(host.state.pending_len(), 0);
    assert!(host.undo_stack.is_empty());

    drop(backend);
    let reopened = Fullfold::open(tmp.path().join("lib")).unwrap();
    let final_item = reopened.item(&id).unwrap();
    assert_eq!(final_item.image_notes[1].text, "图片最新 T1");
    assert_eq!(final_item.video_notes[1].at_ms, 2_500);
}

#[test]
fn toast_undo_confirms_only_after_disk_and_failure_keeps_toast_and_keyboard_retry() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let id = capture_item(&backend, "Toast 生命周期");
    seed_three_notes(&backend, &id);
    let target = MediaNoteTarget::image(id.clone());
    let mut host = TempHost::new();
    host.load(backend.item(&id).unwrap());

    host.enqueue(
        id.clone(),
        target.clone(),
        MediaNotesJobOp::Delete {
            target: target.clone(),
            note_id: "i2".into(),
        },
        PendingRecovery::Delete { restore_draft: None },
    );
    host.deliver_front(Some(&backend), None);
    let toast_id = host.toast_center.toast.as_ref().expect("删除成功显示撤销 Toast").id;
    assert_eq!(host.toast_center.toast.as_ref().unwrap().kind, ToastKind::Undo);
    assert_eq!(host.toast_center.toast.as_ref().unwrap().text, "已删除");

    // 点击 Toast 撤销：入队后仍显示原操作且隐藏按钮，不提前显示已恢复。
    let claim = host.claim_toast_undo(Instant::now());
    assert!(matches!(
        claim,
        MediaUndoClaim::Claimed {
            feedback: RestoreFeedback::Toast { toast_id: got, .. },
            ..
        } if got == toast_id
    ));
    let toast = host.toast_center.toast.as_ref().unwrap();
    assert_eq!(toast.kind, ToastKind::Undo);
    assert_eq!(toast.text, "已删除");
    assert!(toast.undo_pending);
    assert_eq!(host.state.pending_len(), 1);
    assert!(host.state.has_pending_restore(), "媒体恢复在途必须驱动 undo_in_flight 阻挡连撤");
    assert!(host.undo_stack.is_empty(), "恢复在途期间动作已从栈中取走");

    // 写盘失败：不显示已恢复；动作回栈、Toast 恢复为可点击重试。
    host.deliver_front(Some(&backend), Some(Err("模拟恢复写盘失败".into())));
    let toast = host.toast_center.toast.as_ref().unwrap();
    assert_eq!(toast.kind, ToastKind::Undo);
    assert!(!toast.undo_pending);
    assert_eq!(toast.id, toast_id);
    assert_eq!(toast.text, "恢复失败，可点击重试");
    assert_eq!(host.undo_stack.len(), 1);
    assert_eq!(host.state.pending_len(), 0);
    assert!(!host.state.has_pending_restore(), "恢复失败回栈后可重试，不再占用在途阻挡");
    assert!(host.notices.iter().any(|(key, ..)| key == "media-note-restore"));
    assert_eq!(backend.item(&id).unwrap().image_notes.len(), 2, "失败未假恢复");

    // Toast 重试成功：真正落盘后才原地显示已恢复。
    let claim = host.claim_toast_undo(Instant::now());
    assert!(matches!(claim, MediaUndoClaim::Claimed { .. }));
    host.deliver_front(Some(&backend), None);
    let toast = host.toast_center.toast.as_ref().unwrap();
    assert_eq!(toast.kind, ToastKind::Resolved);
    assert_eq!(toast.text, "已恢复");
    assert_eq!(backend.item(&id).unwrap().image_notes.len(), 3);
    assert_eq!(host.undo_stack.len(), 0);

    // 再删一条，用键盘撤销并让它失败，再按键盘重试成功。
    host.enqueue(
        id.clone(),
        target.clone(),
        MediaNotesJobOp::Delete {
            target: target.clone(),
            note_id: "i3".into(),
        },
        PendingRecovery::Delete { restore_draft: None },
    );
    host.deliver_front(Some(&backend), None);
    let claim = host.claim_keyboard_undo(Instant::now());
    assert!(matches!(claim, MediaUndoClaim::Claimed { .. }));
    host.deliver_front(Some(&backend), Some(Err("模拟键盘恢复失败".into())));
    assert_eq!(host.undo_stack.len(), 1);
    assert_eq!(host.toast_center.toast.as_ref().unwrap().kind, ToastKind::Undo);
    assert!(!host.toast_center.toast.as_ref().unwrap().undo_pending);
    assert_eq!(host.toast_center.toast.as_ref().unwrap().text, "恢复失败，可点击重试");
    let claim = host.claim_keyboard_undo(Instant::now());
    assert!(matches!(claim, MediaUndoClaim::Claimed { .. }));
    assert!(host.state.has_pending_restore(), "键盘恢复在途同样阻挡更早撤销");
    host.deliver_front(Some(&backend), None);
    assert!(!host.state.has_pending_restore());
    assert_eq!(host.toast_center.toast.as_ref().unwrap().kind, ToastKind::Resolved);
    assert_eq!(host.toast_center.toast.as_ref().unwrap().text, "已恢复");
    assert_eq!(backend.item(&id).unwrap().image_notes.len(), 3);
    assert!(host.undo_stack.is_empty());
}

#[test]
fn toast_confirmation_does_not_touch_newer_notification_or_wrong_action_order() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let id = capture_item(&backend, "通知隔离");
    seed_three_notes(&backend, &id);
    let target = MediaNoteTarget::image(id.clone());
    let mut host = TempHost::new();
    host.load(backend.item(&id).unwrap());

    // 1) 恢复在途时出现新的状态通知：旧恢复成功不得把新通知改成“已恢复”。
    host.enqueue(
        id.clone(),
        target.clone(),
        MediaNotesJobOp::Delete {
            target: target.clone(),
            note_id: "i2".into(),
        },
        PendingRecovery::Delete { restore_draft: None },
    );
    host.deliver_front(Some(&backend), None);
    let claim = host.claim_toast_undo(Instant::now());
    assert!(matches!(claim, MediaUndoClaim::Claimed { .. }));
    host.toast_center.push_status("新状态通知".into(), Instant::now());
    host.deliver_front(Some(&backend), None);
    let toast = host.toast_center.toast.as_ref().unwrap();
    assert_eq!(toast.kind, ToastKind::Status);
    assert_eq!(toast.text, "新状态通知");
    assert_eq!(backend.item(&id).unwrap().image_notes.len(), 3);

    // 2) 新的可撤销 Toast 也不得被旧恢复的成功覆盖。
    host.enqueue(
        id.clone(),
        target.clone(),
        MediaNotesJobOp::Delete {
            target: target.clone(),
            note_id: "i3".into(),
        },
        PendingRecovery::Delete { restore_draft: None },
    );
    host.deliver_front(Some(&backend), None);
    assert!(matches!(host.claim_toast_undo(Instant::now()), MediaUndoClaim::Claimed { .. }));
    let newer = host.toast_center.push_undo("新删除操作".into(), Instant::now());
    host.deliver_front(Some(&backend), None);
    let toast = host.toast_center.toast.as_ref().unwrap();
    assert_eq!(toast.id, newer);
    assert_eq!(toast.kind, ToastKind::Undo);
    assert_eq!(toast.text, "新删除操作");
    assert!(!toast.undo_pending);

    // 3) 旧恢复失败时后来动作已在栈顶：失败动作回原位置，不与新 Toast 串位。
    host.enqueue(
        id.clone(),
        target.clone(),
        MediaNotesJobOp::Delete {
            target: target.clone(),
            note_id: "i2".into(),
        },
        PendingRecovery::Delete { restore_draft: None },
    );
    host.deliver_front(Some(&backend), None);
    assert!(matches!(host.claim_toast_undo(Instant::now()), MediaUndoClaim::Claimed { .. }));
    let newer_toast = host
        .toast_center
        .push_undo("已将其他条目移入回收站".into(), Instant::now());
    host.undo_stack.push(UndoAction::Trash { ids: vec!["other".into()] });
    host.deliver_front(Some(&backend), Some(Err("模拟旧恢复失败".into())));
    assert_eq!(host.undo_stack.len(), 2);
    assert!(matches!(host.undo_stack[0], UndoAction::MediaNotesRestore { .. }));
    assert!(matches!(host.undo_stack[1], UndoAction::Trash { .. }));
    let toast = host.toast_center.toast.as_ref().unwrap();
    assert_eq!(toast.id, newer_toast);
    assert_eq!(toast.text, "已将其他条目移入回收站");
    assert!(!toast.undo_pending);
    // 新 Toast 对应的是栈顶的非媒体动作，不能被旧的媒体动作劫持。
    assert!(matches!(
        host.claim_toast_undo(Instant::now()),
        MediaUndoClaim::NotMedia
    ));
    host.undo_stack.pop();
    let claim = host.claim_keyboard_undo(Instant::now());
    assert!(matches!(claim, MediaUndoClaim::Claimed { .. }));
    host.deliver_front(Some(&backend), None);
    assert_eq!(host.state.pending_len(), 0);
}

#[test]
fn library_switch_defers_queued_saves_then_opens_latest_target_only_after_disk() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let id = capture_item(&backend, "连续保存切库");
    seed_three_notes(&backend, &id);
    let target = MediaNoteTarget::image(id.clone());
    let mut host = TempHost::new();
    host.load(backend.item(&id).unwrap());
    let new_path = tmp.path().join("new-lib");
    let latest_path = tmp.path().join("latest-lib");

    let d1 = draft_for(Some("i1"), "第一笔");
    let d2 = draft_for(Some("i2"), "第二笔");
    host.enqueue(
        id.clone(),
        target.clone(),
        MediaNotesJobOp::Save {
            target: target.clone(),
            draft: d1.clone(),
            now: 10,
        },
        PendingRecovery::Save {
            draft: d1,
            reopen_editor: true,
        },
    );
    host.enqueue(
        id.clone(),
        target.clone(),
        MediaNotesJobOp::Save {
            target: target.clone(),
            draft: d2.clone(),
            now: 20,
        },
        PendingRecovery::Save {
            draft: d2,
            reopen_editor: true,
        },
    );
    let plan = host.request_switch(new_path.clone());
    assert_eq!(plan, LibrarySwitchPlan::Deferred(new_path.clone()));
    assert_eq!(host.state.deferred_library_switch.as_deref(), Some(new_path.as_path()));
    assert!(host.open_dispatch.is_empty(), "队列未清空绝不提前发切库");
    // 等待期间快速再次请求：最新目标生效，仍不发送。
    assert_eq!(
        host.request_switch(latest_path.clone()),
        LibrarySwitchPlan::Deferred(latest_path.clone())
    );
    assert_eq!(host.state.deferred_library_switch.as_deref(), Some(latest_path.as_path()));

    // 第一笔落盘：仍有一笔未发，切库继续延后。
    host.deliver_front(Some(&backend), None);
    assert_eq!(host.state.pending_len(), 1);
    assert!(host.open_dispatch.is_empty());
    // 第二笔落盘：队列清空后才真正发出最近一次切库目标。
    host.deliver_front(Some(&backend), None);
    assert_eq!(host.state.pending_len(), 0);
    assert_eq!(host.open_dispatch, vec![latest_path.clone()]);
    assert!(host.state.library_switch_in_flight);
    assert!(host.state.deferred_library_switch.is_none());

    let disk = backend.item(&id).unwrap();
    assert_eq!(disk.image_notes[0].text, "第一笔");
    assert_eq!(disk.image_notes[1].text, "第二笔");

    // 切库请求已发出后：任何新标注修改被门禁拒绝且不产生跨库请求。
    assert!(crate::app::media_notes_switch::media_note_edit_block_reason(&host.state).is_some());
    let pending_action = UndoAction::MediaNotesRestore {
        library_generation: host.state.library_generation,
        item_id: id.clone(),
        target: target.clone(),
        image_note: Some((0, img_note("i1", "不应写入"))),
        video_note: None,
    };
    assert!(enqueue_media_restore_action(
        &mut host.state,
        pending_action,
        RestoreFeedback::None,
        true
    )
    .is_err());
    assert_eq!(host.state.pending_len(), 0);
    // 快速二次切换：在途时明确阻止，不叠加第二个 Job::Open。
    let quick = host.request_switch(new_path.clone());
    assert!(matches!(quick, LibrarySwitchPlan::Blocked(ref reason) if reason.contains("正在切换")));
    assert_eq!(host.open_dispatch, vec![latest_path.clone()]);

    // 切库失败：释放门禁，原库数据与草稿仍保留，可重新切换。
    let saved_draft = draft_for(Some("i1"), "未提交草稿");
    host.state.drafts.insert(target.clone(), saved_draft.clone());
    library_switch_open_failed(&mut host.state);
    assert!(!host.state.library_switch_in_flight);
    assert_eq!(host.state.drafts.get(&target), Some(&saved_draft));
    assert_eq!(backend.item(&id).unwrap().image_notes[1].text, "第二笔");
    // 原库仍有未保存草稿：新的切库请求明确阻止且不删除草稿。
    let blocked = host.request_switch(new_path.clone());
    assert!(matches!(blocked, LibrarySwitchPlan::Blocked(ref reason) if reason.contains("草稿")));
    assert!(host.open_dispatch.len() == 1);
    assert_eq!(host.state.drafts.get(&target), Some(&saved_draft));
    host.state.drafts.remove(&target);
    let retry = host.request_switch(new_path.clone());
    assert_eq!(retry, LibrarySwitchPlan::SendNow(new_path.clone()));
    assert_eq!(host.open_dispatch, vec![latest_path, new_path]);
    host.state.reset_for_library();
    assert!(!host.state.library_switch_in_flight);
    assert!(host.state.deferred_library_switch.is_none());
}

#[test]
fn switch_failure_preserves_old_library_draft_and_cancels_pending_switch() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let id = capture_item(&backend, "切库失败保全");
    seed_three_notes(&backend, &id);
    let target = MediaNoteTarget::image(id.clone());
    let mut host = TempHost::new();
    host.load(backend.item(&id).unwrap());
    let new_path = tmp.path().join("another-lib");

    let d1 = draft_for(Some("i1"), "失败草稿");
    let d2 = draft_for(Some("i3"), "后续成功");
    host.enqueue(
        id.clone(),
        target.clone(),
        MediaNotesJobOp::Save {
            target: target.clone(),
            draft: d1.clone(),
            now: 10,
        },
        PendingRecovery::Save {
            draft: d1.clone(),
            reopen_editor: true,
        },
    );
    host.enqueue(
        id.clone(),
        target.clone(),
        MediaNotesJobOp::Save {
            target: target.clone(),
            draft: d2.clone(),
            now: 20,
        },
        PendingRecovery::Save {
            draft: d2,
            reopen_editor: true,
        },
    );
    assert!(matches!(
        host.request_switch(new_path.clone()),
        LibrarySwitchPlan::Deferred(_)
    ));
    assert_eq!(host.state.deferred_library_switch.as_deref(), Some(new_path.as_path()));

    // 第一笔写盘失败：恢复完整草稿、取消延后的切库，不发送 Job::Open。
    host.deliver_front(Some(&backend), Some(Err("模拟保存失败".into())));
    assert_eq!(host.state.drafts.get(&target), Some(&d1));
    assert!(host.state.deferred_library_switch.is_none());
    assert!(host.open_dispatch.is_empty());
    assert!(host
        .notices
        .iter()
        .any(|(key, title, _)| key == "media-note-switch" && title == "已取消切换储存库"));
    assert_eq!(backend.item(&id).unwrap().image_notes[0].text, "图一", "失败不落盘");
    // 队列继续处理下一笔，但仍不切库。
    host.deliver_front(Some(&backend), None);
    assert!(host.open_dispatch.is_empty());
    assert_eq!(host.state.drafts.get(&target), Some(&d1));
    assert_eq!(backend.item(&id).unwrap().image_notes[2].text, "后续成功");

    // 用户重试失败草稿并成功：旧库数据更新；之后再次切库才真正发送。
    let retry = host.state.remove_draft(&target).unwrap();
    host.enqueue(
        id.clone(),
        target.clone(),
        MediaNotesJobOp::Save {
            target: target.clone(),
            draft: retry.clone(),
            now: 30,
        },
        PendingRecovery::Save {
            draft: retry,
            reopen_editor: true,
        },
    );
    host.deliver_front(Some(&backend), None);
    assert_eq!(backend.item(&id).unwrap().image_notes[0].text, "失败草稿");
    assert!(matches!(
        host.request_switch(new_path.clone()),
        LibrarySwitchPlan::SendNow(_)
    ));
    assert_eq!(host.open_dispatch, vec![new_path]);
}

#[test]
fn switch_in_flight_blocks_new_submissions_and_rapid_second_switch() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let id = capture_item(&backend, "切换时提交");
    seed_three_notes(&backend, &id);
    let target = MediaNoteTarget::image(id.clone());
    let mut host = TempHost::new();
    host.load(backend.item(&id).unwrap());
    let path_a = tmp.path().join("a-lib");
    let path_b = tmp.path().join("b-lib");

    assert_eq!(host.request_switch(path_a.clone()), LibrarySwitchPlan::SendNow(path_a.clone()));
    assert!(host.state.library_switch_in_flight);
    assert_eq!(host.open_dispatch, vec![path_a.clone()]);

    // 切库请求已发出时又提交：编辑、保存与撤销都被统一门禁阻止，草稿不丢。
    let draft = draft_for(Some("i2"), "切换时新输入");
    host.state.drafts.insert(target.clone(), draft.clone());
    assert!(crate::app::media_notes_switch::media_note_edit_block_reason(&host.state).is_some());
    let action = UndoAction::MediaNotesRestore {
        library_generation: host.state.library_generation,
        item_id: id.clone(),
        target: target.clone(),
        image_note: Some((0, img_note("i1", "不应恢复"))),
        video_note: None,
    };
    host.undo_stack.push(action.clone());
    assert!(enqueue_media_restore_action(
        &mut host.state,
        action,
        RestoreFeedback::None,
        true
    )
    .is_err());
    assert_eq!(host.state.pending_len(), 0);
    assert_eq!(host.state.drafts.get(&target), Some(&draft));
    assert_eq!(backend.item(&id).unwrap().image_notes[1].text, "图二");

    // 快速二次切换：明确阻止且不排第二个 Open。
    let again = host.request_switch(path_b.clone());
    assert!(matches!(again, LibrarySwitchPlan::Blocked(ref reason) if reason.contains("正在切换")));
    assert_eq!(host.open_dispatch, vec![path_a.clone()]);

    // 切库失败：门禁释放，原库与草稿保留，可再次发起切换。
    library_switch_open_failed(&mut host.state);
    assert!(!host.state.library_switch_in_flight);
    assert_eq!(host.state.drafts.get(&target), Some(&draft));
    host.state.drafts.clear();
    host.undo_stack.clear();
    assert_eq!(host.request_switch(path_b.clone()), LibrarySwitchPlan::SendNow(path_b.clone()));
    assert_eq!(host.open_dispatch, vec![path_a, path_b]);
}


fn wait_exit_bg(bg: &Bg, mut check: impl FnMut(&Msg) -> bool) -> Msg {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        while let Ok(msg) = bg.rx.try_recv() {
            if check(&msg) {
                return msg;
            }
        }
        assert!(
            std::time::Instant::now() < deadline,
            "等待后台回包超时"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn open_exit_bg(root: &std::path::Path) -> Bg {
    let bg = Bg::start();
    bg.send(Job::Open {
        path: root.to_path_buf(),
    });
    match wait_exit_bg(&bg, |msg| matches!(msg, Msg::Opened(_))) {
        Msg::Opened(Ok(_)) => {}
        Msg::Opened(Err(error)) => panic!("打开临时库失败：{error}"),
        _ => unreachable!(),
    }
    bg
}

fn send_front_exit_op(host: &mut TempHost, bg: &Bg) -> Option<u64> {
    let front = host.state.claim_front_media_op_for_dispatch()?;
    let request_id = front.request_id;
    bg.send(Job::PatchMediaNotes {
        id: front.item_id,
        library_gen: front.library_generation,
        target: front.target,
        request_id,
        op: front.op,
    });
    Some(request_id)
}

fn handle_exit_patched_msg(host: &mut TempHost, msg: Msg) -> (bool, bool) {
    let Msg::MediaNotesPatched {
        id,
        library_gen,
        target,
        request_id,
        result,
    } = msg
    else {
        panic!("预期 MediaNotesPatched，收到其他消息");
    };
    let matched_front = host.state.library_generation == library_gen
        && host.state.front_pending_op().is_some_and(|front| {
            front.library_generation == library_gen
                && front.item_id == id
                && front.target == target
                && front.request_id == request_id
        });
    let failed = result.is_err();
    let _ = handle_media_notes_patched(host, id, library_gen, target, request_id, result);
    (matched_front, failed)
}

fn video_with_active_exit_download() -> VideoState {
    let mut video = VideoState::default();
    video.downloads.insert(
        ("cap_dl".into(), "v0".into()),
        crate::VideoDlUi {
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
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

#[test]
fn exit_request_blocks_unsubmitted_and_deferred_drafts_without_autosave() {
    let target = MediaNoteTarget::image("draft_item");
    let deferred_target = MediaNoteTarget::video("draft_item", "v0");
    let mut state = MediaNotesState::new();
    state.reset_for_library();
    // 模拟退出入口已把编辑框最新输入同步进草稿；未提交文字必须阻止退出。
    state
        .drafts
        .insert(target.clone(), draft_for(None, " 还没提交的标注文字 "));
    state.deferred_drafts.push((
        deferred_target.clone(),
        draft_for(None, "暂存的失败草稿"),
    ));
    assert!(media_notes_has_unsaved_drafts(&state));
    let blockers = ExitBlockers::from_states(&VideoState::default(), &state);
    assert!(blockers.unsaved_drafts && !blockers.pending_media_ops);

    let mut controller = ExitController::new();
    let decision = controller.request(ExitIntent::CloseWindow, ExitTrigger::User, blockers);
    assert_eq!(
        decision,
        ExitDecision::BlockedUnsavedDrafts {
            retry_intent: ExitIntent::CloseWindow
        }
    );
    assert!(!controller.has_pending());
    assert_eq!(controller.retry_intent(), Some(ExitIntent::CloseWindow));
    assert!(
        state.pending_ops.is_empty(),
        "退出被草稿阻止时绝不能擅自把草稿保存为正式笔记"
    );
    assert_eq!(state.drafts[&target].text, " 还没提交的标注文字 ");

    // 重试但草稿仍未保存：再次取消、原样保留，且 deferred 草稿仍可找回。
    let retry = controller.request(
        ExitIntent::CloseWindow,
        ExitTrigger::User,
        ExitBlockers::from_states(&VideoState::default(), &state),
    );
    assert_eq!(
        retry,
        ExitDecision::BlockedUnsavedDrafts {
            retry_intent: ExitIntent::CloseWindow
        }
    );
    let recovered = state
        .take_deferred_draft(&deferred_target)
        .expect("deferred 草稿应可找回");
    assert_eq!(recovered.text, "暂存的失败草稿");
    assert_eq!(state.drafts[&target].text, " 还没提交的标注文字 ");

    // 只剩空白草稿时不算未提交内容；普通关窗应无挂起立即放行。
    state.drafts.insert(target.clone(), draft_for(None, "   \n"));
    assert!(!media_notes_has_unsaved_drafts(&state));
    let allow = controller.request(
        ExitIntent::CloseWindow,
        ExitTrigger::User,
        ExitBlockers::from_states(&VideoState::default(), &state),
    );
    assert_eq!(allow, ExitDecision::AllowNow);
    assert_eq!(controller.retry_intent(), None);

    // 单独存在非空 deferred 草稿同样阻止（包括平台正常终止），且不产生正式保存。
    state.deferred_drafts.push((
        deferred_target,
        draft_for(None, "另一个 deferred 草稿"),
    ));
    let blocked = controller.request(
        ExitIntent::QuitApp,
        ExitTrigger::PlatformTermination,
        ExitBlockers::from_states(&VideoState::default(), &state),
    );
    assert_eq!(
        blocked,
        ExitDecision::BlockedUnsavedDrafts {
            retry_intent: ExitIntent::QuitApp
        }
    );
    assert!(state.pending_ops.is_empty());
    assert_eq!(controller.retry_intent(), Some(ExitIntent::QuitApp));
}

#[test]
fn exit_real_bg_waits_past_1_5s_and_drains_multiple_queued_saves() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("exit-delay-lib");
    let seed = Fullfold::open(&root).unwrap();
    let id = capture_item(&seed, "退出延迟落盘");
    seed_three_notes(&seed, &id);
    drop(seed);

    let bg = open_exit_bg(&root);
    let mut host = TempHost::new();
    let target = MediaNoteTarget::image(id.clone());
    let d1 = draft_for(Some("i1"), "延迟一点六秒后的第一笔");
    let d2 = draft_for(None, "排队等待的第二笔");
    let (req1, start1) = host.enqueue(
        id.clone(),
        target.clone(),
        MediaNotesJobOp::Save {
            target: target.clone(),
            draft: d1.clone(),
            now: 1,
        },
        PendingRecovery::Save {
            draft: d1,
            reopen_editor: true,
        },
    );
    let (req2, start2) = host.enqueue(
        id.clone(),
        target.clone(),
        MediaNotesJobOp::Save {
            target: target.clone(),
            draft: d2.clone(),
            now: 2,
        },
        PendingRecovery::Save {
            draft: d2,
            reopen_editor: true,
        },
    );
    assert!(start1 && !start2, "串行队列同一时刻仅发送队首");

    let mut controller = ExitController::new();
    let decision = controller.request(
        ExitIntent::CloseWindow,
        ExitTrigger::User,
        ExitBlockers::from_states(&VideoState::default(), &host.state),
    );
    let token = match decision {
        ExitDecision::Wait {
            pending,
            gate: ExitGate::WaitMedia,
            watchdog: Some(token),
        } => {
            assert_eq!(pending.intent, ExitIntent::CloseWindow);
            assert_eq!(pending.trigger, ExitTrigger::User);
            token
        }
        other => panic!("预期进入媒体保存等待，得到 {other:?}"),
    };
    // 与 AppView 一致：退出优先撤销延后切库。
    host.state.deferred_library_switch = None;

    assert_eq!(send_front_exit_op(&mut host, &bg), Some(req1));
    assert_eq!(
        send_front_exit_op(&mut host, &bg),
        None,
        "同一队首在途不允许重复投递"
    );

    // 旧实现固定 1.5 秒同步超时会在此时截断放弃；新协调器必须继续等待。
    let started = std::time::Instant::now();
    std::thread::sleep(std::time::Duration::from_millis(1600));
    assert!(started.elapsed() >= std::time::Duration::from_millis(1600));
    assert!(controller.has_pending(), "等待超过 1.5 秒不得自行放弃退出等待");
    assert_eq!(controller.gate(), Some(ExitGate::WaitMedia));
    assert_eq!(controller.retry_intent(), None);

    let msg1 = wait_exit_bg(&bg, |msg| {
        matches!(msg, Msg::MediaNotesPatched { request_id, .. } if *request_id == req1)
    });
    let (matched1, failed1) = handle_exit_patched_msg(&mut host, msg1);
    assert!(matched1 && !failed1);
    let progress1 = controller.media_response_progress(
        matched1,
        failed1,
        ExitBlockers::from_states(&VideoState::default(), &host.state),
    );
    let token2 = match progress1 {
        ExitProgress::Waiting {
            pending,
            gate: ExitGate::WaitMedia,
            watchdog: Some(token),
        } => {
            assert_eq!(pending.intent, ExitIntent::CloseWindow);
            token
        }
        other => panic!("第一笔成功后应继续等待第二笔，得到 {other:?}"),
    };
    assert_ne!(token2, token, "每笔成功后看门狗应续期");
    assert_eq!(
        controller.timeout_watchdog(token),
        None,
        "旧看门狗令牌不得取消新续期的等待"
    );
    assert!(controller.has_pending());
    assert!(host.state.has_pending_ops());

    assert_eq!(send_front_exit_op(&mut host, &bg), Some(req2));
    assert_ne!(req1, req2);
    let msg2 = wait_exit_bg(&bg, |msg| {
        matches!(msg, Msg::MediaNotesPatched { request_id, .. } if *request_id == req2)
    });
    let (matched2, failed2) = handle_exit_patched_msg(&mut host, msg2);
    assert!(matched2 && !failed2);
    let progress2 = controller.media_response_progress(
        matched2,
        failed2,
        ExitBlockers::from_states(&VideoState::default(), &host.state),
    );
    match progress2 {
        ExitProgress::Complete(pending) => {
            assert_eq!(pending.intent, ExitIntent::CloseWindow);
            assert_eq!(pending.trigger, ExitTrigger::User);
        }
        other => panic!("队列排空后应完成退出，得到 {other:?}"),
    }
    assert!(!controller.has_pending());
    assert!(host.state.drafts.is_empty());
    drop(bg);
    let item = reopen_disk(&root).item(&id).unwrap();
    assert_eq!(item.image_notes.len(), 4);
    assert_eq!(item.image_notes[0].text, "延迟一点六秒后的第一笔");
    assert!(item.image_notes.iter().any(|note| note.text == "排队等待的第二笔"));
}

#[test]
fn exit_media_failure_cancels_keeps_draft_and_retry_then_saves() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("exit-fail-lib");
    let seed = Fullfold::open(&root).unwrap();
    let id = capture_item(&seed, "退出失败重试");
    seed_three_notes(&seed, &id);
    drop(seed);

    let bg = open_exit_bg(&root);
    let mut host = TempHost::new();
    let target = MediaNoteTarget::image(id.clone());
    // 真实后台失败：编辑一个不存在的记录 ID。保存入口会先移除活动草稿，失败由共享恢复放回。
    let bad = draft_for(Some("missing_note"), "失败草稿必须完整保留");
    let (_, start) = host.enqueue(
        id.clone(),
        target.clone(),
        MediaNotesJobOp::Save {
            target: target.clone(),
            draft: bad.clone(),
            now: 1,
        },
        PendingRecovery::Save {
            draft: bad.clone(),
            reopen_editor: true,
        },
    );
    assert!(start);
    let mut controller = ExitController::new();
    let decision = controller.request(
        ExitIntent::CloseWindow,
        ExitTrigger::User,
        ExitBlockers::from_states(&VideoState::default(), &host.state),
    );
    assert!(matches!(
        decision,
        ExitDecision::Wait {
            gate: ExitGate::WaitMedia,
            watchdog: Some(_),
            ..
        }
    ));
    host.state.deferred_library_switch = None;

    let req1 = send_front_exit_op(&mut host, &bg).expect("应发送失败请求");
    let msg1 = wait_exit_bg(&bg, |msg| {
        matches!(msg, Msg::MediaNotesPatched { request_id, .. } if *request_id == req1)
    });
    if let Msg::MediaNotesPatched { result, .. } = &msg1 {
        assert!(result.is_err(), "缺失编辑目标应触发真实后台失败");
    }
    let (matched1, failed1) = handle_exit_patched_msg(&mut host, msg1);
    assert!(matched1 && failed1);
    assert_eq!(
        host.state.drafts.get(&target).map(|draft| draft.text.as_str()),
        Some("失败草稿必须完整保留"),
        "失败后完整草稿必须自动恢复"
    );
    assert!(!host.state.has_pending_ops());
    assert!(
        host.notices.iter().any(|(key, title, _)| {
            key == "media-note-save" && title.contains("标注未保存")
        }),
        "失败必须走用户可见通知，不能只写 warn 日志"
    );
    assert_eq!(reopen_disk(&root).item(&id).unwrap().image_notes.len(), 3);

    let progress = controller.media_response_progress(
        matched1,
        failed1,
        ExitBlockers::from_states(&VideoState::default(), &host.state),
    );
    let failed_pending = match progress {
        ExitProgress::MediaFailed(pending) => pending,
        other => panic!("队首保存失败应立即取消退出，得到 {other:?}"),
    };
    assert_eq!(
        failed_pending,
        PendingExit {
            intent: ExitIntent::CloseWindow,
            trigger: ExitTrigger::User
        }
    );
    assert!(!controller.has_pending());
    assert_eq!(controller.retry_intent(), Some(ExitIntent::CloseWindow));
    assert!(host.state.drafts.contains_key(&target), "取消退出不得丢草稿");

    // 点重试时草稿尚未显式保存：仍然阻止并保留，绝不擅自保存草稿为正式笔记。
    let retry_blocked = controller.request(
        ExitIntent::CloseWindow,
        ExitTrigger::User,
        ExitBlockers::from_states(&VideoState::default(), &host.state),
    );
    assert_eq!(
        retry_blocked,
        ExitDecision::BlockedUnsavedDrafts {
            retry_intent: ExitIntent::CloseWindow
        }
    );
    assert!(host.state.pending_ops.is_empty());
    assert_eq!(
        host.state.drafts.get(&target).map(|draft| draft.text.as_str()),
        Some("失败草稿必须完整保留")
    );

    // 用户显式保存恢复的草稿（模拟 save_media_note_editor 移除草稿并入队）后再重试退出。
    let mut retry_draft = host.state.remove_draft(&target).unwrap();
    retry_draft.edit_id = None;
    let (_, start_retry) = host.enqueue(
        id.clone(),
        target.clone(),
        MediaNotesJobOp::Save {
            target: target.clone(),
            draft: retry_draft.clone(),
            now: 5,
        },
        PendingRecovery::Save {
            draft: retry_draft,
            reopen_editor: true,
        },
    );
    assert!(start_retry);
    let retry_decision = controller.request(
        ExitIntent::CloseWindow,
        ExitTrigger::User,
        ExitBlockers::from_states(&VideoState::default(), &host.state),
    );
    assert!(matches!(
        retry_decision,
        ExitDecision::Wait {
            gate: ExitGate::WaitMedia,
            watchdog: Some(_),
            ..
        }
    ));
    let req2 = send_front_exit_op(&mut host, &bg).expect("重试应发送保存");
    let msg2 = wait_exit_bg(&bg, |msg| {
        matches!(msg, Msg::MediaNotesPatched { request_id, .. } if *request_id == req2)
    });
    let (matched2, failed2) = handle_exit_patched_msg(&mut host, msg2);
    assert!(matched2 && !failed2);
    let progress2 = controller.media_response_progress(
        matched2,
        failed2,
        ExitBlockers::from_states(&VideoState::default(), &host.state),
    );
    assert!(matches!(
        progress2,
        ExitProgress::Complete(pending)
            if pending.intent == ExitIntent::CloseWindow
                && pending.trigger == ExitTrigger::User
    ));
    assert!(!controller.has_pending());
    assert!(host.state.drafts.is_empty());
    drop(bg);
    let item = reopen_disk(&root).item(&id).unwrap();
    assert_eq!(item.image_notes.len(), 4);
    assert!(item.image_notes.iter().any(|note| note.text == "失败草稿必须完整保留"));
}

#[test]
fn exit_timeout_duplicate_and_platform_requests_preserve_queue() {
    let target = MediaNoteTarget::image("wait_item");
    let mut state = MediaNotesState::new();
    state.reset_for_library();
    let d1 = draft_for(None, "等待中的第一笔");
    let d2 = draft_for(None, "等待中的第二笔");
    let (req1, _) = state.enqueue_media_op(
        "wait_item".into(),
        target.clone(),
        MediaNotesJobOp::Save {
            target: target.clone(),
            draft: d1.clone(),
            now: 1,
        },
        PendingRecovery::Save {
            draft: d1,
            reopen_editor: true,
        },
    );
    let (req2, _) = state.enqueue_media_op(
        "wait_item".into(),
        target.clone(),
        MediaNotesJobOp::Save {
            target: target.clone(),
            draft: d2.clone(),
            now: 2,
        },
        PendingRecovery::Save {
            draft: d2,
            reopen_editor: true,
        },
    );
    let blockers = ExitBlockers::from_states(&VideoState::default(), &state);
    let mut controller = ExitController::new();
    let pending = PendingExit {
        intent: ExitIntent::QuitApp,
        trigger: ExitTrigger::User,
    };
    let token = match controller.request(ExitIntent::QuitApp, ExitTrigger::User, blockers) {
        ExitDecision::Wait {
            pending: got,
            gate: ExitGate::WaitMedia,
            watchdog: Some(token),
        } => {
            assert_eq!(got, pending);
            token
        }
        other => panic!("预期进入媒体等待，得到 {other:?}"),
    };

    // 重复请求幂等：不重启看门狗、不重复排队、不产生第二次等待。
    assert_eq!(
        controller.request(ExitIntent::QuitApp, ExitTrigger::User, blockers),
        ExitDecision::Wait {
            pending,
            gate: ExitGate::WaitMedia,
            watchdog: None
        }
    );
    let platform_pending = PendingExit {
        intent: ExitIntent::QuitApp,
        trigger: ExitTrigger::PlatformTermination,
    };
    assert_eq!(
        controller.request(
            ExitIntent::CloseWindow,
            ExitTrigger::PlatformTermination,
            blockers
        ),
        ExitDecision::Wait {
            pending: platform_pending,
            gate: ExitGate::WaitMedia,
            watchdog: None
        },
        "平台正常终止应升级触发源，且不降级已有 QuitApp 意图"
    );

    // 看门狗：错误/过期令牌无效；正确令牌只取消退出并保留队列与重试入口。
    assert_eq!(controller.timeout_watchdog(token.wrapping_add(999)), None);
    let timed_out = controller
        .timeout_watchdog(token)
        .expect("正确的看门狗令牌应触发超时取消");
    assert_eq!(timed_out, platform_pending);
    assert!(!controller.has_pending());
    assert_eq!(controller.retry_intent(), Some(ExitIntent::QuitApp));
    assert_eq!(controller.timeout_watchdog(token), None, "旧令牌不得重复取消");
    assert_eq!(
        state.pending_len(),
        2,
        "超时只取消退出，绝不放弃已提交保存队列"
    );
    assert_eq!(state.front_pending_op().unwrap().request_id, req1);
    assert_eq!(
        termination_reply_for(timed_out.trigger, false),
        Some(false),
        "平台终止因超时取消时必须回复 NO"
    );
    assert_eq!(termination_reply_for(ExitTrigger::User, false), None);

    // 重试重新进入等待：新令牌有效，旧令牌无效；迟到的非队首回包不碰退出。
    let token2 = match controller.request(
        ExitIntent::QuitApp,
        ExitTrigger::User,
        ExitBlockers::from_states(&VideoState::default(), &state),
    ) {
        ExitDecision::Wait {
            gate: ExitGate::WaitMedia,
            watchdog: Some(token),
            ..
        } => token,
        other => panic!("重试应重新进入等待，得到 {other:?}"),
    };
    assert_ne!(token2, token);
    assert_eq!(
        controller.media_response_progress(
            false,
            true,
            ExitBlockers::from_states(&VideoState::default(), &state)
        ),
        ExitProgress::Idle,
        "非队首/迟到回包不得取消当前退出"
    );
    assert!(controller.has_pending());

    // 第一笔成功后续期；队列仍有第二笔。
    let front = state.front_pending_op().unwrap().clone();
    assert!(state
        .take_media_op_response(
            front.library_generation,
            &front.item_id,
            &front.target,
            front.request_id
        )
        .is_some());
    let token3 = match controller.media_response_progress(
        true,
        false,
        ExitBlockers::from_states(&VideoState::default(), &state),
    ) {
        ExitProgress::Waiting {
            gate: ExitGate::WaitMedia,
            watchdog: Some(token),
            ..
        } => token,
        other => panic!("第一笔后仍应继续等待第二笔，得到 {other:?}"),
    };
    assert_ne!(token3, token2);
    assert_eq!(controller.timeout_watchdog(token2), None);

    // 第二笔成功：队列清空，按平台触发源完成后应回复 YES。
    let front2 = state.front_pending_op().unwrap().clone();
    assert_eq!(front2.request_id, req2);
    assert!(state
        .take_media_op_response(
            front2.library_generation,
            &front2.item_id,
            &front2.target,
            front2.request_id
        )
        .is_some());
    match controller.media_response_progress(
        true,
        false,
        ExitBlockers::from_states(&VideoState::default(), &state),
    ) {
        ExitProgress::Complete(pending) => {
            assert_eq!(pending.intent, ExitIntent::QuitApp);
            assert_eq!(pending.trigger, ExitTrigger::User);
        }
        other => panic!("全部保存完成后应完成退出，得到 {other:?}"),
    }
    assert_eq!(
        termination_reply_for(ExitTrigger::PlatformTermination, true),
        Some(true)
    );

    // 等待期间用户新输入草稿：成功回包也不能放行，必须以未保存草稿取消并回复 NO。
    let mut state2 = MediaNotesState::new();
    state2.reset_for_library();
    state2.enqueue_media_op(
        "wait_item".into(),
        target.clone(),
        MediaNotesJobOp::Save {
            target: target.clone(),
            draft: draft_for(None, "待保存"),
            now: 3,
        },
        PendingRecovery::Save {
            draft: draft_for(None, "待保存"),
            reopen_editor: true,
        },
    );
    let mut controller2 = ExitController::new();
    assert!(matches!(
        controller2.request(
            ExitIntent::QuitApp,
            ExitTrigger::PlatformTermination,
            ExitBlockers::from_states(&VideoState::default(), &state2)
        ),
        ExitDecision::Wait {
            gate: ExitGate::WaitMedia,
            watchdog: Some(_),
            ..
        }
    ));
    state2
        .drafts
        .insert(target.clone(), draft_for(None, "等待期间新敲的草稿"));
    let front3 = state2.front_pending_op().unwrap().clone();
    assert!(state2
        .take_media_op_response(
            front3.library_generation,
            &front3.item_id,
            &front3.target,
            front3.request_id
        )
        .is_some());
    match controller2.media_response_progress(
        true,
        false,
        ExitBlockers::from_states(&VideoState::default(), &state2),
    ) {
        ExitProgress::CancelUnsavedDrafts(pending) => {
            assert_eq!(pending.trigger, ExitTrigger::PlatformTermination);
            assert_eq!(termination_reply_for(pending.trigger, false), Some(false));
        }
        other => panic!("等待期间出现未提交草稿必须取消退出，得到 {other:?}"),
    }
    assert_eq!(
        state2.drafts.get(&target).map(|draft| draft.text.as_str()),
        Some("等待期间新敲的草稿"),
        "取消退出必须保留等待期间输入的草稿"
    );
    assert_eq!(controller2.retry_intent(), Some(ExitIntent::QuitApp));
}

#[test]
fn exit_download_guard_coexists_and_cleanup_never_miscloses() {
    let mut video = video_with_active_exit_download();
    let target = MediaNoteTarget::image("dl_item");
    let mut media = MediaNotesState::new();
    media.reset_for_library();
    media.enqueue_media_op(
        "dl_item".into(),
        target.clone(),
        MediaNotesJobOp::Save {
            target: target.clone(),
            draft: draft_for(None, "下载并存保存"),
            now: 1,
        },
        PendingRecovery::Save {
            draft: draft_for(None, "下载并存保存"),
            reopen_editor: true,
        },
    );
    let blockers = ExitBlockers::from_states(&video, &media);
    assert!(blockers.downloads_need_guard && !blockers.downloads_aborting);
    assert_eq!(blockers.pending_media_ops, true);

    let mut controller = ExitController::new();
    let pending = PendingExit {
        intent: ExitIntent::CloseWindow,
        trigger: ExitTrigger::User,
    };
    assert_eq!(
        controller.request(ExitIntent::CloseWindow, ExitTrigger::User, blockers),
        ExitDecision::Wait {
            pending,
            gate: ExitGate::WaitDownloads,
            watchdog: None
        }
    );
    assert_eq!(
        controller.request(ExitIntent::CloseWindow, ExitTrigger::User, blockers),
        ExitDecision::Wait {
            pending,
            gate: ExitGate::WaitDownloads,
            watchdog: None
        },
        "重复关窗不重开弹窗、不重入"
    );
    // 用户选择继续留在软件：取消退出且不保留重试入口，媒体队列原样保留。
    assert_eq!(controller.cancel_user_dismiss(), Some(pending));
    assert!(!controller.has_pending());
    assert_eq!(controller.retry_intent(), None);
    assert_eq!(media.pending_len(), 1);

    // 系统正常终止 + 下载保护：仍然先等待用户决定。
    let platform_pending = PendingExit {
        intent: ExitIntent::QuitApp,
        trigger: ExitTrigger::PlatformTermination,
    };
    assert_eq!(
        controller.request(ExitIntent::QuitApp, ExitTrigger::PlatformTermination, blockers),
        ExitDecision::Wait {
            pending: platform_pending,
            gate: ExitGate::WaitDownloads,
            watchdog: None
        }
    );
    video.close_guard_open = true;
    let ids = video.begin_close_abort().expect("首次中断应进入清理态");
    assert_eq!(ids, vec!["cap_dl".to_string()]);
    assert!(video.begin_close_abort().is_none(), "清理态防重入");
    let abort_blockers = ExitBlockers::from_states(&video, &media);
    assert!(abort_blockers.downloads_aborting);
    assert!(matches!(
        controller.recheck(abort_blockers, false),
        ExitProgress::Waiting {
            pending,
            gate: ExitGate::WaitDownloadsAbort,
            watchdog: None
        } if pending == platform_pending
    ));

    // 清理完成但媒体保存尚未完成：必须继续等待媒体，不得误关窗/提前终止。
    video.finish_close_abort();
    let progress = controller.recheck(
        ExitBlockers::from_states(&video, &media),
        false,
    );
    let token = match progress {
        ExitProgress::Waiting {
            pending,
            gate: ExitGate::WaitMedia,
            watchdog: Some(token),
        } => {
            assert_eq!(pending, platform_pending);
            token
        }
        other => panic!("下载清理后应继续等待媒体保存，得到 {other:?}"),
    };
    assert!(token > 0);
    let front = media.front_pending_op().unwrap().clone();
    assert!(media
        .take_media_op_response(
            front.library_generation,
            &front.item_id,
            &front.target,
            front.request_id
        )
        .is_some());
    match controller.media_response_progress(
        true,
        false,
        ExitBlockers::from_states(&video, &media),
    ) {
        ExitProgress::Complete(pending) => {
            assert_eq!(pending, platform_pending);
            assert_eq!(termination_reply_for(pending.trigger, true), Some(true));
        }
        other => panic!("下载清理 + 媒体排空后应完成平台终止，得到 {other:?}"),
    }

    // 误关窗回归：保存失败已取消退出后，迟到的下载清理完成不能再产出 Complete/关窗。
    let mut video2 = video_with_active_exit_download();
    let mut media2 = MediaNotesState::new();
    media2.reset_for_library();
    media2.enqueue_media_op(
        "dl_item".into(),
        target.clone(),
        MediaNotesJobOp::Save {
            target,
            draft: draft_for(None, "将失败"),
            now: 2,
        },
        PendingRecovery::Save {
            draft: draft_for(None, "将失败"),
            reopen_editor: true,
        },
    );
    let mut controller2 = ExitController::new();
    assert!(matches!(
        controller2.request(
            ExitIntent::QuitApp,
            ExitTrigger::PlatformTermination,
            ExitBlockers::from_states(&video2, &media2)
        ),
        ExitDecision::Wait {
            gate: ExitGate::WaitDownloads,
            watchdog: None,
            ..
        }
    ));
    video2.close_guard_open = true;
    assert!(video2.begin_close_abort().is_some());
    let failed = controller2.media_response_progress(
        true,
        true,
        ExitBlockers::from_states(&video2, &media2),
    );
    match failed {
        ExitProgress::MediaFailed(pending) => {
            assert_eq!(pending.trigger, ExitTrigger::PlatformTermination);
            assert_eq!(termination_reply_for(pending.trigger, false), Some(false));
        }
        other => panic!("保存失败必须取消退出，得到 {other:?}"),
    }
    assert!(!controller2.has_pending());
    assert_eq!(controller2.retry_intent(), Some(ExitIntent::QuitApp));
    // 之后清理才完成：AppView 的 advance_exit_gate 因无 pending 直接返回；纯状态也不得 Complete。
    video2.finish_close_abort();
    let front2 = media2.front_pending_op().unwrap().clone();
    assert!(media2
        .take_media_op_response(
            front2.library_generation,
            &front2.item_id,
            &front2.target,
            front2.request_id
        )
        .is_some());
    assert_eq!(
        controller2.recheck(
            ExitBlockers::from_states(&video2, &media2),
            false
        ),
        ExitProgress::Idle,
        "保存失败已取消退出后，迟到的下载清理不得误触发关窗/终止"
    );
    assert!(!controller2.has_pending());
    assert_eq!(controller2.retry_intent(), Some(ExitIntent::QuitApp));

    // 清理完成时若已有未提交草稿：取消退出、回复 NO、保留草稿。
    let mut video3 = video_with_active_exit_download();
    let mut media3 = MediaNotesState::new();
    media3.reset_for_library();
    let mut controller3 = ExitController::new();
    assert!(matches!(
        controller3.request(
            ExitIntent::QuitApp,
            ExitTrigger::PlatformTermination,
            ExitBlockers::from_states(&video3, &media3)
        ),
        ExitDecision::Wait {
            gate: ExitGate::WaitDownloads,
            ..
        }
    ));
    let _ = video3.begin_close_abort();
    video3.finish_close_abort();
    media3
        .drafts
        .insert(MediaNoteTarget::image("dl_draft"), draft_for(None, "清理后仍未提交"));
    match controller3.recheck(
        ExitBlockers::from_states(&video3, &media3),
        false,
    ) {
        ExitProgress::CancelUnsavedDrafts(pending) => {
            assert_eq!(pending.trigger, ExitTrigger::PlatformTermination);
            assert_eq!(termination_reply_for(pending.trigger, false), Some(false));
        }
        other => panic!("清理完成但仍有未提交草稿时应取消退出，得到 {other:?}"),
    }
    assert!(!controller3.has_pending());
    assert_eq!(
        media3
            .drafts
            .get(&MediaNoteTarget::image("dl_draft"))
            .map(|draft| draft.text.as_str()),
        Some("清理后仍未提交")
    );

    // 中断清理后曾一次性放行关窗；之后新下载开始必须恢复保护，不能误关。
    let mut video4 = video_with_active_exit_download();
    let _ = video4.begin_close_abort();
    video4.finish_close_abort();
    assert!(video4.allow_close_with_downloads);
    video4.note_download_started();
    assert!(!video4.allow_close_with_downloads);
    video4.downloads.insert(
        ("cap_dl_new".into(), "v0".into()),
        crate::VideoDlUi {
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            downloaded: 0,
            total: Some(100),
            speed_bps: None,
            phase: "download",
            cancelling: false,
            auto_play: false,
        },
    );
    let blockers4 = ExitBlockers::from_states(&video4, &MediaNotesState::new());
    assert!(
        blockers4.downloads_need_guard,
        "新开始的下载必须重新触发下载退出保护"
    );
}

#[test]
fn normal_exit_source_contract_shortcut_and_notice_card() {
    let startup = include_str!("../../src/app/startup.rs");
    let quit_start = startup
        .find("subs.push(cx.on_app_quit")
        .expect("startup.rs 应注册 on_app_quit");
    let quit_end = startup[quit_start..]
        .find("}));")
        .map(|ix| quit_start + ix + 3)
        .unwrap();
    let quit_body = &startup[quit_start..quit_end];
    assert!(
        !quit_body.contains("flush_pending_media_notes")
            && !quit_body.contains("1500")
            && !quit_body.contains("try_recv")
            && !quit_body.contains("thread::sleep"),
        "不可取消的 on_app_quit 不得阻塞等待保存或吞后台消息"
    );
    assert!(quit_body.contains("cancel_apple_auto_requests"));

    let exit_guard = include_str!("../../src/app/exit_guard.rs");
    let outcome_start = exit_guard
        .find("fn request_exit_outcome")
        .expect("exit_guard.rs 应有 request_exit_outcome");
    let outcome = &exit_guard[outcome_start..exit_guard[outcome_start..]
        .find("enum ExitOutcome")
        .map(|ix| outcome_start + ix)
        .unwrap_or(exit_guard.len())];
    let sync_pos = outcome
        .find("sync_media_note_editor_text(cx)")
        .expect("退出入口必须先同步当前编辑框文字");
    let request_pos = outcome
        .find("self.exit.request(")
        .expect("退出入口应交给统一协调器");
    assert!(
        sync_pos < request_pos,
        "必须在判断草稿与发起退出等待之前同步编辑框"
    );
    assert!(
        !exit_guard.contains("save_media_note_editor"),
        "退出/重试路径绝不能擅自保存草稿为正式笔记"
    );
    assert!(
        !exit_guard.contains("try_recv") && !exit_guard.contains("thread::sleep"),
        "退出等待不得同步阻塞或直接抽干后台消息通道"
    );
    assert!(exit_guard.contains(".timer(EXIT_MEDIA_WAIT_TIMEOUT)"));
    assert!(exit_guard.contains("NoticeAction::RetryExit"));
    assert!(exit_guard.contains("notify_important"));
    assert!(exit_guard.contains("handle_app_quit_shortcut"));
    assert!(exit_guard.contains("request_app_quit"));
    assert!(exit_guard.contains("intercept_app_quit_keystroke"));
    let run_desktop = include_str!("../../src/app/run.rs");
    assert!(
        run_desktop.contains("intercept_keystrokes")
            && run_desktop.contains("intercept_app_quit_keystroke"),
        "应用级按键拦截应覆盖对照窗等非主窗焦点下的 ⌘Q"
    );

    // 根键盘绑定已收口到 root_keys.rs：主窗与独立阅读窗共用，⌘Q 必须先于焦点循环。
    let root_keys = include_str!("../../src/app/root_keys.rs");
    let window_render = include_str!("../../src/app/window_render.rs");
    let popout_window = include_str!("../../src/ui/reader_popout/window.rs");
    let check_root_keys = |root_keys: &str,
                           window_render: &str,
                           popout_window: &str|
     -> Result<(), String> {
        let capture_pos = root_keys
            .find("handle_app_quit_shortcut(ev, window, cx)")
            .ok_or_else(|| "根捕获层应拦截 macOS ⌘Q".to_string())?;
        let focus_pos = root_keys
            .find("handle_focus_cycle")
            .ok_or_else(|| "根捕获层应包含焦点循环".to_string())?;
        if capture_pos >= focus_pos {
            return Err("根捕获层必须在焦点循环之前拦截 ⌘Q，确保未提交标注先同步".to_string());
        }
        if !window_render.contains("bind_root_keys(outer, &focus, cx)") {
            return Err("主窗必须挂载 root_keys 根捕获层".to_string());
        }
        if !popout_window.contains("bind_root_keys(base, &focus, cx)") {
            return Err("独立阅读窗必须挂载 root_keys 根捕获层".to_string());
        }
        Ok(())
    };
    check_root_keys(root_keys, window_render, popout_window).unwrap();

    // 内存负例：删掉退出/焦点入口、调换两者顺序、或去掉任一窗口挂载，都必须被拦下。
    let swapped = root_keys
        .replace("handle_app_quit_shortcut(ev, window, cx)", "__FF_QUIT__")
        .replace("handle_focus_cycle", "handle_app_quit_shortcut(ev, window, cx)")
        .replace("__FF_QUIT__", "handle_focus_cycle");
    assert!(
        check_root_keys(&swapped, window_render, popout_window).is_err(),
        "调换 ⌘Q 与焦点循环顺序后应失败"
    );
    assert!(
        check_root_keys(
            &root_keys.replace("handle_app_quit_shortcut(ev, window, cx)", ""),
            window_render,
            popout_window,
        )
        .is_err(),
        "删掉 ⌘Q 捕获后应失败"
    );
    assert!(
        check_root_keys(
            &root_keys.replace("handle_focus_cycle", ""),
            window_render,
            popout_window,
        )
        .is_err(),
        "删掉焦点循环后应失败"
    );
    assert!(
        check_root_keys(
            root_keys,
            &window_render.replace("bind_root_keys(outer, &focus, cx)", "bind_other(outer, &focus, cx)"),
            popout_window,
        )
        .is_err(),
        "主窗去掉根绑定后应失败"
    );
    assert!(
        check_root_keys(
            root_keys,
            window_render,
            &popout_window.replace("bind_root_keys(base, &focus, cx)", "bind_other(base, &focus, cx)"),
        )
        .is_err(),
        "独立阅读窗去掉根绑定后应失败"
    );
    let keyboard = include_str!("../../src/app/keyboard.rs");
    let key_quit = keyboard
        .find("handle_app_quit_shortcut(ev, window, cx)")
        .expect("冒泡键盘入口也应路由 ⌘Q");
    let editor_pos = keyboard[key_quit..]
        .find("0.02 媒体标注编辑框")
        .map(|ix| key_quit + ix)
        .unwrap_or(keyboard.len());
    assert!(
        key_quit < editor_pos,
        "⌘Q 必须先于编辑框吞键分支处理，确保未提交文字被同步"
    );

    let close_guard = include_str!("../../src/ui/video/close_guard.rs");
    assert!(
        !close_guard.contains("window.remove_window"),
        "下载清理完成不得无条件移除窗口，避免保存失败取消退出后误关窗"
    );
    assert!(close_guard.contains("advance_exit_gate"));

    let platform_quit = include_str!("../../src/platform/quit_guard.rs");
    for needle in [
        "class_addMethod",
        "applicationShouldTerminate",
        "application_should_terminate",
        "replyToApplicationShouldTerminate",
        "CFRunLoopGetMain",
        "CFRunLoopPerformBlock",
        "kCFRunLoopCommonModes",
        "CFRunLoopWakeUp",
        "request_app_terminate",
        "NSTerminateLater",
    ] {
        assert!(
            platform_quit.contains(needle),
            "平台退出钩子应包含 {needle}"
        );
    }
    assert!(
        !platform_quit.contains("dispatch_async_f"),
        "quit_guard 不得再用主 dispatch 队列投递终止决策/回复，避免 NSTerminateLater 主队列自锁"
    );
    let persist = include_str!("../../src/app/media_notes_persist.rs");
    assert!(
        !persist.contains("media-note-close")
            && !persist.contains("cancel_close_after_media_notes"),
        "旧无条件关窗逻辑应已移除"
    );
    assert!(persist.contains("on_media_notes_response_for_exit"));

    let mods = |platform, control, alt, shift| gpui_kit::Modifiers {
        platform,
        control,
        alt,
        shift,
        function: false,
    };
    assert!(is_app_quit_shortcut(
        "q",
        mods(true, false, false, false),
        true,
        false
    ));
    assert!(!is_app_quit_shortcut(
        "q",
        mods(true, false, false, false),
        true,
        true
    ));
    assert!(!is_app_quit_shortcut(
        "q",
        mods(true, false, false, false),
        false,
        false
    ));
    assert!(!is_app_quit_shortcut(
        "q",
        mods(false, true, false, false),
        true,
        false
    ));
    assert!(!is_app_quit_shortcut(
        "q",
        mods(true, false, true, false),
        true,
        false
    ));
    assert!(!is_app_quit_shortcut(
        "q",
        mods(true, false, false, true),
        true,
        false
    ));
    assert!(!is_app_quit_shortcut(
        "w",
        mods(true, false, false, false),
        true,
        false
    ));

    // 无任何阻塞时立即放行，不进入等待、不留重试状态（无挂起正常退出）。
    let mut idle = ExitController::new();
    assert_eq!(
        idle.request(
            ExitIntent::CloseWindow,
            ExitTrigger::User,
            ExitBlockers::default()
        ),
        ExitDecision::AllowNow
    );
    assert!(!idle.has_pending());
    assert_eq!(idle.retry_intent(), None);
    assert_eq!(
        idle.request(
            ExitIntent::QuitApp,
            ExitTrigger::PlatformTermination,
            ExitBlockers::default()
        ),
        ExitDecision::AllowNow
    );

    // 失败/等待通知卡同 key 原地更新为可重试，不叠重复卡。
    let t0 = Instant::now();
    let mut center = NoticeCenter::new();
    center.push_card(
        EXIT_NOTICE_KEY,
        "正在保存标注",
        "请稍候",
        Tone::Neutral,
        None,
        t0,
    );
    center.push_card(
        EXIT_NOTICE_KEY,
        "已取消退出",
        "有标注未能保存，草稿已保留可重试。",
        Tone::Danger,
        Some(NoticeAction::RetryExit),
        t0,
    );
    assert_eq!(center.cards.len(), 1);
    assert_eq!(center.cards[0].action, Some(NoticeAction::RetryExit));
    assert_eq!(center.cards[0].tone, Tone::Danger);
}

#[test]
fn video_ready_signal_required_for_controls_and_invalidated_on_page_change() {
    use crate::snapshot_webview::{SnapshotFrame, SnapshotHost, VideoIpcEvent, VideoPage};

    fn frame(item_id: &str, title: &str) -> SnapshotFrame {
        SnapshotFrame {
            mode_snapshot: false,
            video: Some(VideoPage {
                video_id: "v0".into(),
                file: "original.mp4".into(),
                poster: None,
                title: title.into(),
                autoplay: false,
                resume_ms: None,
                is_gif: false,
                native_controls: true,
            }),
            occluded: false,
            destroy: false,
            item_id: item_id.into(),
            files_root: PathBuf::from("tmp/files"),
            source_url: None,
            allowed_file: None,
            origin: (0.0, 0.0),
            size: (640.0, 360.0),
            scale: 1.0,
            clip_rects: None,
        }
    }
    let ready_msg = |generation: u64| {
        format!(r#"{{"type":"video-ready","video_id":"v0","generation":{generation}}}"#)
    };
    let ack_msg = |generation: u64, capture_id: u64| {
        format!(
            r#"{{"type":"video-paused","video_id":"v0","capture_id":{capture_id},"sec":0,"generation":{generation}}}"#
        )
    };

    // 内嵌视频只有 Windows/macOS 支持；Linux 上就绪判定应明确返回“不支持”，
    // 其余事件与暂停捕获状态机仍按同一流程验证。
    let video_supported = cfg!(any(target_os = "windows", target_os = "macos"));
    let assert_ready = |host: &SnapshotHost, mount: &str| {
        let got = host.video_ready_for_mount(mount, "v0");
        if video_supported {
            assert!(got.is_ok(), "{got:?}");
        } else {
            assert!(
                got.err()
                    .is_some_and(|reason| reason.contains("当前平台不支持")),
                "Linux 应明确提示不支持内嵌视频控制"
            );
        }
    };

    let mut host = SnapshotHost::new();
    let first = frame("item_a", "视频 A");
    let job = host.sync(&first).create.expect("首次视频挂载应创建播放页");
    let gen0: u64 = job.url.rsplit_once("&g=").unwrap().1.parse().unwrap();
    assert!(host.video_ready_for_mount("item_a", "v0").is_err());
    assert!(!host.request_pause_capture(1));

    let evals = Rc::new(RefCell::new(Vec::new()));
    let loads = Rc::new(RefCell::new(Vec::new()));
    host.install(
        job.generation,
        FakeVideoLive {
            evals: evals.clone(),
            loads: loads.clone(),
        },
        "item_a",
    );
    // 另测页面脚本比 install 回调更早到达：就绪信号在 Creating 阶段也应被记住。
    let mut early = SnapshotHost::new();
    let early_job = early.sync(&frame("item_early", "早到就绪")).create.unwrap();
    let early_gen: u64 = early_job.url.rsplit_once("&g=").unwrap().1.parse().unwrap();
    assert_eq!(
        early.current_video_event(
            &format!(r#"{{"type":"video-ready","video_id":"v0","generation":{early_gen}}}"#),
            "item_early",
            "v0",
        ),
        Some(VideoIpcEvent::Ready {
            video_id: "v0".into(),
        })
    );
    early.install(
        early_job.generation,
        FakeVideoLive {
            evals: Rc::new(RefCell::new(Vec::new())),
            loads: Rc::new(RefCell::new(Vec::new())),
        },
        "item_early",
    );
    assert_ready(&early, "item_early");
    // 原生 WebView 已安装但脚本尚未执行：明确判未就绪，禁止记笔/跳转命令。
    if video_supported {
        assert!(host
            .video_ready_for_mount("item_a", "v0")
            .err()
            .is_some_and(|reason| reason.contains("脚本尚未就绪")));
    } else {
        assert!(host.video_ready_for_mount("item_a", "v0").is_err());
    }
    assert!(!host.request_pause_capture(1));
    assert!(evals.borrow().is_empty(), "脚本未就绪不得下发任何视频命令");

    // 目标或代次不匹配的就绪信号无效。
    assert!(host.current_video_event(&ready_msg(gen0 + 9), "item_a", "v0").is_none());
    assert!(host.current_video_event(&ready_msg(gen0), "item_b", "v0").is_none());
    assert!(host.video_ready_for_mount("item_a", "v0").is_err());

    // 正确代次+目标的就绪信号到达后才允许操作，暂停 ACK 仍须精确匹配。
    assert_eq!(
        host.current_video_event(&ready_msg(gen0), "item_a", "v0"),
        Some(VideoIpcEvent::Ready {
            video_id: "v0".into(),
        })
    );
    assert_ready(&host, "item_a");
    assert!(host.request_pause_capture(5));
    assert!(evals.borrow().last().is_some_and(|js| js.contains("pausecap:5")));
    assert_eq!(
        host.current_video_event(&ack_msg(gen0, 5), "item_a", "v0"),
        Some(VideoIpcEvent::Paused {
            video_id: "v0".into(),
            capture_id: 5,
            sec: 0.0,
        })
    );
    assert!(host.current_video_event(&ack_msg(gen0 + 9, 5), "item_a", "v0").is_none());

    // 换页（即使同一条目同一视频槽位，只要页面规格变化触发重载）立即失效。
    let second = frame("item_a", "视频 A 第二页");
    assert!(host.sync(&second).create.is_none());
    let gen1 = gen0 + 1;
    assert!(!loads.borrow().is_empty(), "换页必须真实 load 新页面");
    assert!(host.video_ready_for_mount("item_a", "v0").is_err());
    assert!(!host.request_pause_capture(6));
    assert!(host.current_video_event(&ready_msg(gen0), "item_a", "v0").is_none());
    assert!(host.current_video_event(&ack_msg(gen0, 5), "item_a", "v0").is_none());
    assert_eq!(
        host.current_video_event(&ready_msg(gen1), "item_a", "v0"),
        Some(VideoIpcEvent::Ready {
            video_id: "v0".into(),
        })
    );
    assert_ready(&host, "item_a");
    assert!(host.request_pause_capture(6));
    assert_eq!(
        host.current_video_event(&ack_msg(gen1, 6), "item_a", "v0"),
        Some(VideoIpcEvent::Paused {
            video_id: "v0".into(),
            capture_id: 6,
            sec: 0.0,
        })
    );

    // 销毁后立即回到未就绪。
    host.destroy();
    assert!(host.video_ready_for_mount("item_a", "v0").is_err());
    assert!(!host.request_pause_capture(7));
}

#[test]
fn delete_capture_message_precedes_patched_through_real_bg_worker() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("bg-lib");
    let seed = Fullfold::open(&root).unwrap();
    let id = capture_item(&seed, "后台顺序");
    seed_three_notes(&seed, &id);
    drop(seed);

    let bg = Bg::start();
    let wait = |check: &mut dyn FnMut(&Msg) -> bool| -> Msg {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            while let Ok(msg) = bg.rx.try_recv() {
                if check(&msg) {
                    return msg;
                }
            }
            assert!(std::time::Instant::now() < deadline, "等待后台回包超时");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    bg.send(Job::Open { path: root });
    match wait(&mut |msg| matches!(msg, Msg::Opened(_))) {
        Msg::Opened(Ok(_)) => {}
        Msg::Opened(Err(error)) => panic!("打开临时库失败：{error}"),
        _ => unreachable!(),
    }
    let target = MediaNoteTarget::image(id.clone());
    // 必须先收到捕获消息；若 Patched 先到则下面的等待会超时，顺序被真实验证。
    bg.send(Job::PatchMediaNotes {
        id: id.clone(),
        library_gen: 1,
        target: target.clone(),
        request_id: 71,
        op: MediaNotesJobOp::Delete {
            target,
            note_id: "i2".into(),
        },
    });
    match wait(&mut |msg| matches!(msg, Msg::MediaNotesDeleteCaptured { request_id: 71, .. })) {
        Msg::MediaNotesDeleteCaptured {
            id: got_id,
            library_gen,
            request_id,
            snapshot,
            ..
        } => {
            assert_eq!(got_id, id);
            assert_eq!(library_gen, 1);
            assert_eq!(request_id, 71);
            match snapshot.expect("删除应带权威快照") {
                crate::state::media_notes_queue::DeletedNoteSnapshot::Image { index, note } => {
                    assert_eq!(index, 1);
                    assert_eq!(note.id, "i2");
                    assert_eq!(note.text, "图二");
                }
                other => panic!("预期图片快照，得到 {other:?}"),
            }
        }
        _ => unreachable!(),
    }
    match wait(&mut |msg| matches!(msg, Msg::MediaNotesPatched { request_id: 71, .. })) {
        Msg::MediaNotesPatched { result, .. } => {
            let item = result.unwrap();
            assert_eq!(
                item.image_notes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(),
                vec!["i1", "i3"]
            );
        }
        _ => unreachable!(),
    }
    drop(bg);
}

#[test]
fn open_draft_selection_values_active_then_deferred_then_fresh() {
    let mut state = MediaNotesState::new();
    state.reset_for_library();
    let video = MediaNoteTarget::video("open_item", "v0");
    let other = MediaNoteTarget::video("open_item", "v1");

    // 1) 没有任何草稿：返回本次新构造的草稿（保留视频时间点）。
    let fresh = NoteDraft::new_video(4321, 100);
    let picked = state.take_open_draft_or(&video, fresh.clone());
    assert_eq!(picked, fresh);
    assert!(state.drafts.is_empty() && state.deferred_drafts.is_empty());

    // 2) 仅有暂存失败草稿：取回该草稿并从暂存集合移除，不采用新草稿。
    let mut deferred = NoteDraft::new_video(1200, 50);
    deferred.text = "失败前写下的视频笔记".to_string();
    state.deferred_drafts.push((video.clone(), deferred.clone()));
    let picked = state.take_open_draft_or(&video, NoteDraft::new_video(9999, 200));
    assert_eq!(picked, deferred);
    assert!(state.deferred_drafts.is_empty(), "取回后不得再次暂存");

    // 3) 活动草稿非空：优先活动草稿，不动暂存集合。
    let mut active = NoteDraft::new_video(2400, 60);
    active.text = "正在写的活动草稿".to_string();
    state.drafts.insert(video.clone(), active.clone());
    state.deferred_drafts.push((video.clone(), deferred.clone()));
    let picked = state.take_open_draft_or(&video, NoteDraft::new_video(1, 1));
    assert_eq!(picked, active);
    assert_eq!(state.deferred_drafts.len(), 1);

    // 4) 活动草稿是空白新草稿：仍取回暂存失败草稿。
    state.drafts.insert(video.clone(), NoteDraft::new_video(777, 70));
    let picked = state.take_open_draft_or(&video, NoteDraft::new_video(1, 1));
    assert_eq!(picked, deferred);
    assert!(state.deferred_drafts.is_empty());

    // 5) 其他视频槽位的暂存草稿不会被误取。
    let mut other_draft = NoteDraft::new_video(3333, 80);
    other_draft.text = "另一个视频槽位".to_string();
    state.deferred_drafts.push((other.clone(), other_draft));
    let fresh = NoteDraft::new_video(555, 90);
    assert_eq!(state.take_open_draft_or(&video, fresh.clone()), fresh);
    assert_eq!(state.deferred_drafts.len(), 1);
}
