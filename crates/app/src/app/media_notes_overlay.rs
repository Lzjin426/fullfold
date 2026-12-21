//! 视频放大灯箱页内标注浮层（`#ffnote`）的宿主协调：权威列表回填、串行队列接入、
//! 目标/代次校验、草稿暂存与结果回传。浮层显隐只走 JS 命令通道，绝不改动 `VideoPage`。

use fullfold_core::media_notes::{normalized_video_id, MEDIA_NOTE_MAX_CHARS, MEDIA_NOTES_MAX};

use crate::platform::webview::js_escape::safe_json_value;
use crate::platform::webview::VideoIpcEvent;
use crate::state::media_notes::*;
use crate::state::media_notes_queue::*;
use crate::*;

pub(crate) fn overlay_issue_message(issue: &MediaNotesDraftIssue) -> String {
    match issue {
        MediaNotesDraftIssue::Empty => crate::i18n::t("请先填写标注内容").to_string(),
        MediaNotesDraftIssue::TooLong { count } => crate::i18n::tf(
            "标注不能超过 {max} 字（当前 {count} 字），请删减后再保存",
            &[
                (
                    "max",
                    format!("{}", fullfold_core::media_notes::MEDIA_NOTE_MAX_CHARS),
                ),
                ("count", format!("{count}")),
            ],
        ),
        MediaNotesDraftIssue::TooMany { existing } => crate::i18n::tf(
            "最多保存 {max} 条标注（当前 {count} 条），请先删除不需要的标注",
            &[
                (
                    "max",
                    format!("{}", fullfold_core::media_notes::MEDIA_NOTES_MAX),
                ),
                ("count", format!("{existing}")),
            ],
        ),
        MediaNotesDraftIssue::MissingEdit => {
            crate::i18n::t("要编辑的标注已不存在，请复制内容后重新添加").to_string()
        }
    }
}

/// 页内浮层暂存草稿：优先从同目标已存在记录继承时间/创建信息；记录已消失时保留为新草稿不丢字。
pub(crate) fn overlay_draft_stash(
    note: Option<&fullfold_core::VideoNote>,
    at_ms: u64,
    text: &str,
    now: i64,
) -> NoteDraft {
    let mut draft = match note {
        Some(note) => NoteDraft::from_video_note(note),
        None => NoteDraft::new_video(at_ms, now),
    };
    draft.text = text.to_string();
    draft
}

impl AppView {
    pub(crate) fn video_notes_overlay_target(
        &self,
        video_id: &str,
    ) -> std::result::Result<MediaNoteTarget, String> {
        if self.space != AppSpace::Clips {
            return Err(crate::i18n::t("当前视频尚未准备好，请稍后再试").to_string());
        }
        let Some(target) = self.media_notes_current_target() else {
            return Err(crate::i18n::t("当前视频尚未准备好，请稍后再试").to_string());
        };
        let MediaNoteTarget::Video { video_id: current_vid, .. } = &target else {
            return Err(crate::i18n::t("当前视频尚未准备好，请稍后再试").to_string());
        };
        if current_vid != video_id
            || !self
                .video
                .active_video
                .as_ref()
                .is_some_and(|(_, vid)| vid == video_id)
        {
            return Err(crate::i18n::t("当前视频尚未准备好，请稍后再试").to_string());
        }
        Ok(target)
    }

    fn send_video_note_result(
        &self,
        video_id: &str,
        op_id: &str,
        result: &std::result::Result<(), String>,
    ) {
        let Some((item_id, active_vid)) = self.video.active_video.as_ref() else {
            return;
        };
        if active_vid != video_id {
            return;
        }
        self.snapshot_webview.send_video_note_result(
            item_id,
            video_id,
            op_id,
            result.is_ok(),
            result.as_ref().err().map(String::as_str).unwrap_or(""),
        );
    }

    pub(crate) fn video_notes_overlay_payload(
        &self,
        target: &MediaNoteTarget,
    ) -> Option<String> {
        let MediaNoteTarget::Video { item_id, video_id } = target else {
            return None;
        };
        let item = self.media_notes_item(item_id)?;
        let notes = notes_for_video(&item.video_notes, video_id);
        let notes_json: Vec<serde_json::Value> = notes
            .iter()
            .map(|note| {
                serde_json::json!({
                    "id": note.id,
                    "at_ms": note.at_ms,
                    "at": format_note_timestamp(note.at_ms),
                    "text": note.text,
                })
            })
            .collect();
        let draft_json = self
            .media_notes
            .drafts
            .get(target)
            .map(|draft| {
                serde_json::json!({
                    "edit_id": draft.edit_id,
                    "at_ms": draft.at_ms,
                    "text": draft.text,
                })
            })
            .unwrap_or(serde_json::Value::Null);
        let value = serde_json::json!({
            "theme": if self.palette.is_dark { "dark" } else { "light" },
            "selected": self.media_notes.selected_note_id(target),
            "notes": notes_json,
            "total_count": item.video_notes.len(),
            "max_chars": MEDIA_NOTE_MAX_CHARS,
            "max_notes": MEDIA_NOTES_MAX,
            "draft": draft_json,
            "labels": {
                "title": crate::i18n::t("视频笔记"),
                "empty": crate::i18n::t("还没有标注，点击“记下当前画面”记录这一刻。"),
                "add": crate::i18n::t("记下当前画面"),
                "continue": crate::i18n::t("继续编辑草稿"),
                "edit": crate::i18n::t("编辑"),
                "delete": crate::i18n::t("删除"),
                "close": crate::i18n::t("关闭"),
                "save": crate::i18n::t("保存"),
                "cancel": crate::i18n::t("取消"),
                "placeholder": crate::i18n::t("记下这一刻…"),
                "missing": crate::i18n::t("要编辑的标注已不存在，请复制内容后重新添加"),
            },
        });
        Some(safe_json_value(&value))
    }

    /// 按当前灯箱/面板状态把权威浮层数据推给当前播放页；只在灯箱内显示页内浮层。
    pub(crate) fn sync_video_notes_overlay(&mut self) {
        let Some((item_id, video_id)) = self.video.lightbox.clone() else {
            self.snapshot_webview.hide_video_overlay();
            return;
        };
        let target = MediaNoteTarget::video(item_id, video_id);
        let open = self.media_notes_current_target().as_ref() == Some(&target)
            && self.media_notes.panel_open_for(&target);
        let mount_item = target.item_id().to_string();
        let mount_vid = target.video_id().unwrap_or("v0").to_string();
        if open && let Some(payload) = self.video_notes_overlay_payload(&target) {
            self.snapshot_webview
                .sync_video_overlay(&mount_item, &mount_vid, true, &payload);
            return;
        }
        self.snapshot_webview
            .sync_video_overlay(&mount_item, &mount_vid, false, "{}");
    }

    fn enqueue_overlay_save(
        &mut self,
        target: MediaNoteTarget,
        op_id: &str,
        edit_note_id: Option<&str>,
        at_ms: u64,
        text: &str,
        cx: &mut Context<Self>,
    ) -> std::result::Result<(), String> {
        if let Some(reason) =
            crate::app::media_notes_switch::media_note_edit_block_reason(&self.media_notes)
        {
            return Err(reason);
        }
        let item = self
            .media_notes_item(target.item_id())
            .cloned()
            .ok_or_else(|| crate::i18n::t("当前条目尚未加载完成，请稍后重试").to_string())?;
        let now = crate::app::media_notes::media_notes_now_ms();
        let mut draft = match edit_note_id {
            Some(note_id) => {
                let want_vid = target.video_id().unwrap_or("v0");
                let note = item
                    .video_notes
                    .iter()
                    .filter(|note| normalized_video_id(&note.video_id) == want_vid)
                    .find(|note| note.id == note_id)
                    .ok_or_else(|| {
                        crate::i18n::t("要编辑的标注已不存在，请复制内容后重新添加").to_string()
                    })?;
                NoteDraft::from_video_note(note)
            }
            None => NoteDraft::new_video(at_ms, now),
        };
        draft.text = text.to_string();
        if let Some(issue) = draft_save_issue(&target, &draft, &item) {
            return Err(overlay_issue_message(&issue));
        }
        if overlay_draft_blocks_save(self.media_notes.drafts.get(&target), &draft) {
            return Err(Self::overlay_conflict_error());
        }
        self.media_notes.remove_draft(&target);
        let request_id = self.enqueue_media_note_op(
            target.item_id().to_string(),
            target.clone(),
            MediaNotesJobOp::Save {
                target: target.clone(),
                draft: draft.clone(),
                now,
            },
            PendingRecovery::Save {
                draft,
                reopen_editor: false,
            },
        );
        // 重新入队时收起任何隐藏的 GPUI 编辑框状态，避免回包误重开原生输入框。
        if self
            .media_notes
            .editor
            .as_ref()
            .is_some_and(|editor| editor.target == target)
        {
            self.media_notes.editor = None;
            self.media_notes.editor_bounds.set(None);
        }
        self.media_notes
            .track_video_overlay_op(request_id, target, op_id.to_string());
        cx.notify();
        Ok(())
    }

    fn handle_overlay_add(
        &mut self,
        video_id: String,
        op_id: String,
        at_ms: u64,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let result = match self.video_notes_overlay_target(&video_id) {
            Ok(target) => self.enqueue_overlay_save(target, &op_id, None, at_ms, &text, cx),
            Err(reason) => Err(reason),
        };
        if let Err(reason) = result {
            let failed: std::result::Result<(), String> = Err(reason);
            self.send_video_note_result(&video_id, &op_id, &failed);
        }
    }

    fn handle_overlay_update(
        &mut self,
        video_id: String,
        op_id: String,
        note_id: String,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let result = match self.video_notes_overlay_target(&video_id) {
            Ok(target) => self.enqueue_overlay_save(
                target,
                &op_id,
                Some(&note_id),
                0,
                &text,
                cx,
            ),
            Err(reason) => Err(reason),
        };
        if let Err(reason) = result {
            let failed: std::result::Result<(), String> = Err(reason);
            self.send_video_note_result(&video_id, &op_id, &failed);
        }
    }

    fn handle_overlay_delete(
        &mut self,
        video_id: String,
        op_id: String,
        note_id: String,
        cx: &mut Context<Self>,
    ) {
        let result = match self.video_notes_overlay_target(&video_id) {
            Ok(target) => match self.enqueue_delete_media_note(target.clone(), note_id) {
                Ok(request_id) => {
                    self.media_notes.track_video_overlay_op(
                        request_id,
                        target,
                        op_id.clone(),
                    );
                    cx.notify();
                    Ok(())
                }
                Err(err) => Err(match err {
                    crate::app::media_notes::DeleteMediaNoteError::NotCurrent => {
                        crate::i18n::t("当前视频尚未准备好，请稍后再试").to_string()
                    }
                    crate::app::media_notes::DeleteMediaNoteError::SwitchInFlight => {
                        crate::i18n::t("正在切换储存库，请稍候再操作标注").to_string()
                    }
                    crate::app::media_notes::DeleteMediaNoteError::Duplicate => {
                        crate::i18n::t("操作进行中，请稍候").to_string()
                    }
                    crate::app::media_notes::DeleteMediaNoteError::MissingItem => {
                        crate::i18n::t("当前条目尚未加载完成，请稍后重试").to_string()
                    }
                    crate::app::media_notes::DeleteMediaNoteError::MissingNote => {
                        crate::i18n::t("标注已不存在，请刷新后重试").to_string()
                    }
                }),
            },
            Err(reason) => Err(reason),
        };
        if let Err(reason) = result {
            let failed: std::result::Result<(), String> = Err(reason);
            self.send_video_note_result(&video_id, &op_id, &failed);
        }
    }

    fn handle_overlay_stash(
        &mut self,
        video_id: String,
        note_id: Option<String>,
        at_ms: u64,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let (target, is_teardown) = match self.video_notes_overlay_target(&video_id) {
            Ok(target) => (target, false),
            Err(_) => {
                let Some(target) = self
                    .media_notes
                    .video_overlay_teardown_target
                    .clone()
                    .filter(|target| target.video_id() == Some(video_id.as_str()))
                else {
                    return;
                };
                self.media_notes.video_overlay_teardown_target = None;
                (target, true)
            }
        };
        self.apply_overlay_stash_text(target, note_id.as_deref(), at_ms, &text, cx);
        if !is_teardown && self.media_notes.video_overlay_editing {
            self.media_notes.video_overlay_draft_synced = false;
        }
    }

    fn handle_overlay_close(&mut self, video_id: String, cx: &mut Context<Self>) {
        let Ok(target) = self.video_notes_overlay_target(&video_id) else {
            return;
        };
        if self.media_notes.panel_target.as_ref() == Some(&target) {
            self.media_notes.panel_target = None;
            self.media_notes.panel_bounds.set(None);
        }
        self.media_notes.video_overlay_editing = false;
        self.media_notes.video_overlay_draft_synced = true;
        self.sync_video_notes_overlay();
        cx.notify();
    }

    fn handle_overlay_jump(&mut self, video_id: String, note_id: String, cx: &mut Context<Self>) {
        let Ok(target) = self.video_notes_overlay_target(&video_id) else {
            return;
        };
        let Some(item) = self.media_notes_item(target.item_id()).cloned() else {
            return;
        };
        let want_vid = target.video_id().unwrap_or("v0");
        let Some(note) = item
            .video_notes
            .iter()
            .filter(|note| normalized_video_id(&note.video_id) == want_vid)
            .find(|note| note.id == note_id)
        else {
            return;
        };
        let at_ms = note.at_ms;
        self.media_notes_jump_record(target, note_id, at_ms, cx);
    }

    /// 统一处理页内标注浮层 IPC；所有操作都校验当前条目/视频目标与页面代次。
    pub(crate) fn handle_video_note_ipc(
        &mut self,
        event: VideoIpcEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            VideoIpcEvent::NoteAdd {
                video_id,
                op_id,
                at_ms,
                text,
            } => self.handle_overlay_add(video_id, op_id, at_ms, text, cx),
            VideoIpcEvent::NoteUpdate {
                video_id,
                op_id,
                note_id,
                text,
            } => self.handle_overlay_update(video_id, op_id, note_id, text, cx),
            VideoIpcEvent::NoteDelete {
                video_id,
                op_id,
                note_id,
            } => self.handle_overlay_delete(video_id, op_id, note_id, cx),
            VideoIpcEvent::NoteStash {
                video_id,
                note_id,
                at_ms,
                text,
            } => self.handle_overlay_stash(video_id, note_id, at_ms, text, cx),
            VideoIpcEvent::NoteFlush {
                video_id,
                flush_id,
                editing,
                pending_save,
                note_id,
                at_ms,
                text,
            } => self.handle_overlay_flush(
                video_id,
                flush_id,
                editing,
                pending_save,
                note_id,
                at_ms,
                text,
                window,
                cx,
            ),
            VideoIpcEvent::NoteClose { video_id } => self.handle_overlay_close(video_id, cx),
            VideoIpcEvent::NoteJump { video_id, note_id } => {
                self.handle_overlay_jump(video_id, note_id, cx)
            }
            VideoIpcEvent::NoteEditing { video_id, editing } => {
                if self.video_notes_overlay_target(&video_id).is_ok() {
                    self.media_notes.video_overlay_editing = editing;
                    self.media_notes.video_overlay_draft_synced = !editing;
                }
            }
            _ => {}
        }
    }

    /// 串行队列回包后：先回传操作结果，再回填权威列表与恢复后的草稿。
    pub(crate) fn finish_video_note_overlay_op(
        &mut self,
        request_id: u64,
        error: Option<String>,
    ) {
        let Some(binding) = self.media_notes.take_video_overlay_op(request_id) else {
            return;
        };
        let video_id = binding.target.video_id().unwrap_or("v0").to_string();
        self.snapshot_webview.send_video_note_result(
            binding.target.item_id(),
            &video_id,
            &binding.op_id,
            error.is_none(),
            error.as_deref().unwrap_or(""),
        );
        self.sync_video_notes_overlay();
    }
}

#[cfg(test)]
#[path = "../../tests/unit/video_overlay_tests.rs"]
mod video_overlay_tests;
