//! 媒体标注桌面操作链：上下文解析、草稿编辑、持久化补丁、失败回滚与删除撤销。

use crate::state::media_notes::*;
use crate::state::media_notes_queue::{MediaNotesJobOp, PendingRecovery};
use crate::*;
use fullfold_core::media_notes::{clean_note_text, clamp_note_coord, normalized_video_id};
use fullfold_core::{ImageNote, VideoNote};

pub(crate) enum DeleteMediaNoteError {
    NotCurrent,
    SwitchInFlight,
    Duplicate,
    MissingItem,
    MissingNote,
}

pub(crate) fn media_notes_now_ms() -> i64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub(crate) fn media_notes_snapshot(item: &Item) -> NotesSnapshot {
    // 真相源读取不做任何规范化/截断：历史超限记录原样保留与展示。
    NotesSnapshot {
        image_notes: item.image_notes.clone(),
        video_notes: item.video_notes.clone(),
    }
}

impl AppView {
    /// 当前预览/播放器上下文对应的媒体标注目标。
    ///
    /// 仅主图库的图片快看/详情、视频快看/详情、视频放大灯箱与正文原位活跃视频可编辑；
    /// 外部只读仓库、回收站与非主库来源一律不产生目标。
    pub(crate) fn media_notes_current_target(&self) -> Option<MediaNoteTarget> {
        if self.navigation.nav == NavSel::Trash {
            return None;
        }
        match self.space {
            AppSpace::Gallery => {
                let ov = self
                    .modal
                    .overlay
                    .as_ref()
                    .filter(|ov| !ov.closing && ov.source == PreviewSource::Gallery)?;
                let item = self.collection.items.get(ov.index)?;
                if item.origin.is_some() {
                    return None;
                }
                match item.kind {
                    ItemKind::Image => Some(MediaNoteTarget::image(item.id.clone())),
                    ItemKind::Video => Some(MediaNoteTarget::video(item.id.clone(), "v0")),
                    _ => None,
                }
            }
            AppSpace::Clips => {
                let clip_id = self
                    .clip_reader
                    .as_ref()
                    .and_then(|clip| clip.item.as_ref())
                    .map(|item| item.id.as_str());
                if let Some((item_id, video_id)) = self.video.lightbox.clone()
                    && clip_id == Some(item_id.as_str())
                {
                    return Some(MediaNoteTarget::video(item_id, video_id));
                }
                let (item_id, video_id) = self.video.active_video.clone()?;
                if clip_id == Some(item_id.as_str()) {
                    Some(MediaNoteTarget::video(item_id, video_id))
                } else {
                    None
                }
            }
        }
    }

    /// 当前上下文若为图片目标，返回其键（画布右键/单击标注用）。
    pub(crate) fn media_notes_image_target(&self) -> Option<MediaNoteTarget> {
        self.media_notes_current_target()
            .filter(|target| matches!(target, MediaNoteTarget::Image { .. }))
    }

    /// 读取已加载的完整条目（主图库选中项、阅读器当前文章或多选缓存）。
    pub(crate) fn media_notes_item(&self, item_id: &str) -> Option<&Item> {
        if let Some(item) = self
            .clip_reader
            .as_ref()
            .and_then(|clip| clip.item.as_ref())
            .filter(|item| item.id == item_id)
        {
            return Some(item);
        }
        if let Some((cur, item, _)) = &self.collection.sel_item {
            if cur == item_id {
                return Some(item);
            }
        }
        self.collection
            .sel_items
            .iter()
            .find(|item| item.id == item_id)
    }

    /// 只把标注字段写回内存里已加载的条目副本，不触碰其他字段。
    pub(crate) fn apply_media_notes_to_loaded_items(
        &mut self,
        item_id: &str,
        image_notes: Option<Vec<ImageNote>>,
        video_notes: Option<Vec<VideoNote>>,
    ) {
        let patch_item = |item: &mut Item| {
            if item.id != item_id {
                return;
            }
            if let Some(notes) = &image_notes {
                item.image_notes = notes.clone();
            }
            if let Some(notes) = &video_notes {
                item.video_notes = notes.clone();
            }
        };
        if let Some((cur, item, _)) = &mut self.collection.sel_item {
            if cur == item_id {
                patch_item(item);
            }
        }
        for item in &mut self.collection.sel_items {
            patch_item(item);
        }
        if let Some(item) = self
            .clip_reader
            .as_mut()
            .and_then(|clip| clip.item.as_mut())
            .filter(|item| item.id == item_id)
        {
            patch_item(item);
        }
    }

    /// 上下文切换清理：保留按目标隔离的草稿，只收起面板/编辑框并保存输入文字，绝不串到新目标。
    pub(crate) fn sync_media_notes_context(&mut self, cx: &mut Context<Self>) {
        let current = self.media_notes_current_target();
        if !self.media_notes.context_initialized {
            self.media_notes.context_initialized = true;
            self.media_notes.context_target = current;
            return;
        }
        if self.media_notes.context_target == current {
            return;
        }
        if let Some(editor) = self.media_notes.editor.as_ref() {
            if Some(&editor.target) != current.as_ref() {
                let target = editor.target.clone();
                let text = editor.input.read(cx).value().to_string();
                self.media_notes.update_editor_text(&target, &text);
                let empty = self
                    .media_notes
                    .drafts
                    .get(&target)
                    .is_some_and(|draft| clean_note_text(&draft.text).is_empty());
                if empty {
                    self.media_notes.drafts.remove(&target);
                }
            }
        }
        self.media_notes.editor = None;
        self.media_notes.editor_bounds.set(None);
        self.media_notes.panel_target = None;
        self.media_notes.panel_bounds.set(None);
        self.media_notes.reset_video_overlay_runtime();
        // 切换上下文/媒体使尚未返回的暂停捕获作废，迟到 ACK 会被忽略。
        self.media_notes.pending_pen_capture = None;
        if let Some((target, _)) = &self.media_notes.selected {
            if Some(target) != current.as_ref() {
                self.media_notes.selected = None;
            }
        }
        if matches!(
            self.navigation.context_menu.as_ref().map(|menu| &menu.kind),
            Some(ContextMenuKind::MediaImageNote { .. })
        ) {
            self.navigation.context_menu = None;
        }
        self.media_notes.bar_bounds.set(None);
        self.media_notes.rail_bounds.set(None);
        self.media_notes.context_target = current;
    }

    /// 把输入框当前文字同步回草稿（不关闭编辑框）。
    pub(crate) fn sync_media_note_editor_text(&mut self, cx: &mut Context<Self>) {
        let Some((target, input)) = self
            .media_notes
            .editor
            .as_ref()
            .map(|editor| (editor.target.clone(), editor.input.clone()))
        else {
            return;
        };
        let text = input.read(cx).value().to_string();
        self.media_notes.update_editor_text(&target, &text);
    }

    /// 关闭编辑框但保留非空草稿（Esc / 切面板 / 点画布外 / 切上下文）。
    pub(crate) fn close_media_note_editor_stash(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.media_notes.editor.as_ref().map(|e| e.target.clone()) else {
            return;
        };
        self.sync_media_note_editor_text(cx);
        self.media_notes.editor = None;
        self.media_notes.editor_bounds.set(None);
        let empty = self
            .media_notes
            .drafts
            .get(&target)
            .map(|draft| clean_note_text(&draft.text).is_empty())
            .unwrap_or(false);
        if empty {
            self.media_notes.drafts.remove(&target);
        }
    }

    /// 取消/丢弃草稿并关闭编辑框（明确的「取消」按钮）。
    pub(crate) fn discard_media_note_editor(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = self.media_notes.editor.take() {
            self.media_notes.drafts.remove(&editor.target);
        }
        self.media_notes.editor_bounds.set(None);
        cx.notify();
    }

    pub(crate) fn open_draft_editor(
        &mut self,
        target: MediaNoteTarget,
        draft: NoteDraft,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(reason) = crate::app::media_notes_switch::media_note_edit_block_reason(&self.media_notes) {
            self.notify_important("media-note-switch", crate::i18n::t("标注未保存"), reason, true, None);
            cx.notify();
            return;
        }
        self.media_notes.drafts.insert(target.clone(), draft.clone());
        let placeholder = if target.is_video() {
            crate::i18n::t("记下这一刻…")
        } else {
            crate::i18n::t("写下标注…")
        };
        let initial = draft.text.clone();
        let input = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx).placeholder(placeholder);
            if !initial.is_empty() {
                state.set_value(initial.clone(), window, cx);
            }
            state
        });
        let focus = input.read(cx).focus_handle(cx);
        focus.focus(window, cx);
        let observed_target = target.clone();
        let observe = cx.observe(&input, move |this, entity, cx| {
            let text = entity.read(cx).value().to_string();
            if this
                .media_notes
                .update_editor_text(&observed_target, &text)
            {
                cx.notify();
            }
        });
        self.media_notes.editor_bounds.set(None);
        self.media_notes.editor = Some(NoteEditor {
            target,
            input,
            _observe: Some(observe),
        });
        cx.notify();
    }

    /// 打开图片新标注或继续已有草稿（右键「在此标注」与面板打开时点图共用）。
    pub(crate) fn media_notes_open_image_new(
        &mut self,
        target: MediaNoteTarget,
        x: f32,
        y: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.media_notes_current_target().as_ref() != Some(&target) || target.is_video() {
            return;
        }
        if self.navigation.context_menu.is_some() {
            self.navigation.context_menu = None;
        }
        self.close_media_note_editor_stash(cx);
        let fresh = NoteDraft::new_image(clamp_note_coord(x), clamp_note_coord(y), media_notes_now_ms());
        let draft = self.media_notes.take_open_draft_or(&target, fresh);
        self.open_draft_editor(target, draft, window, cx);
    }

    /// 点击已有标注的铅笔：优先继续当前草稿，否则载入该记录。
    pub(crate) fn media_notes_edit_note(
        &mut self,
        target: MediaNoteTarget,
        note_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.media_notes_current_target().as_ref() != Some(&target) {
            return;
        }
        self.close_media_note_editor_stash(cx);
        if let Some(existing) = self.media_notes.drafts.get(&target).cloned() {
            if !existing.is_new() || !clean_note_text(&existing.text).is_empty() {
                self.media_notes_pause_if_ready(&target);
                self.open_draft_editor(target, existing, window, cx);
                return;
            }
        }
        let Some(item) = self.media_notes_item(target.item_id()).cloned() else {
            return;
        };
        let draft = match &target {
            MediaNoteTarget::Image { .. } => item
                .image_notes
                .iter()
                .find(|note| note.id == note_id)
                .map(NoteDraft::from_image_note),
            MediaNoteTarget::Video { video_id, .. } => item
                .video_notes
                .iter()
                .filter(|note| normalized_video_id(&note.video_id) == *video_id)
                .find(|note| note.id == note_id)
                .cloned()
                .map(|note| NoteDraft::from_video_note(&note)),
        };
        let Some(draft) = draft else {
            return;
        };
        self.media_notes_pause_if_ready(&target);
        self.open_draft_editor(target, draft, window, cx);
    }

    /// 面板上的「继续编辑草稿 / 记下当前画面」与进度条旁小笔共用入口。
    pub(crate) fn media_notes_pen_or_resume(
        &mut self,
        target: MediaNoteTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.media_notes_current_target().as_ref() != Some(&target) {
            return;
        }
        if let Some(reason) = crate::app::media_notes_switch::media_note_edit_block_reason(&self.media_notes) {
            self.notify_important("media-note-switch", crate::i18n::t("标注未保存"), reason, true, None);
            cx.notify();
            return;
        }
        let lightbox_target = target.is_video()
            && self
                .video
                .lightbox
                .as_ref()
                .is_some_and(|(item_id, video_id)| {
                    item_id == target.item_id() && Some(video_id.as_str()) == target.video_id()
                });
        if lightbox_target {
            if self.video_overlay_target_usable(&target) {
                if self.media_notes.panel_target.as_ref() != Some(&target) {
                    self.media_notes.panel_bounds.set(None);
                    self.media_notes.panel_target = Some(target);
                }
                self.sync_video_notes_overlay();
                self.snapshot_webview.eval_video_cmd("overlay:add");
                cx.notify();
                return;
            }
            if self.media_notes.panel_target.as_ref() != Some(&target) {
                // 灯箱页内浮层未就绪/失败：明确提示，不静默挂起 panel_target。
                if let Err(reason) = self.media_notes_video_ready_error(&target) {
                    self.notify_video_not_ready(&reason);
                    cx.notify();
                    return;
                }
            }
            // 面板已经打开（例如进入灯箱前已打开）时继续走下方 GPUI 编辑卡兜底。
        }
        let existing = self
            .media_notes
            .drafts
            .get(&target)
            .filter(|draft| {
                !target.is_video()
                    || !draft.is_new()
                    || !clean_note_text(&draft.text).is_empty()
            })
            .cloned();
        if let Some(draft) = existing {
            self.media_notes_pause_if_ready(&target);
            self.open_draft_editor(target, draft, window, cx);
            return;
        }
        if target.is_video() {
            // 未 Ready / 创建失败 / 无活动播放器时明确拒绝新建，绝不拿 0 或旧时钟冒充。
            if let Err(reason) = self.media_notes_video_ready_error(&target) {
                self.notify_video_not_ready(&reason);
                return;
            }
            // 暂停捕获专用 ACK：请求号绑定目标与库代次，只认精确 `video-paused` 回包。
            let capture_id = self.media_notes.next_request_id();
            if !self.snapshot_webview.request_pause_capture(capture_id) {
                self.notify_video_not_ready(&crate::i18n::t("视频播放器尚未就绪，请稍后再试").to_string());
                return;
            }
            let pending = PendingPenCapture {
                target: target.clone(),
                library_generation: self.media_notes.library_generation,
                capture_id,
            };
            self.media_notes.pending_pen_capture = Some(pending);
            let timeout_target = target.clone();
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(MEDIA_NOTE_CAPTURE_TIMEOUT)
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.media_notes_pen_capture_timeout(timeout_target, capture_id, cx);
                });
            })
            .detach();
            cx.notify();
        }
    }

    /// 收到播放页暂停回传后，以精确时间点打开视频新草稿。
    pub(crate) fn open_media_video_note_at(
        &mut self,
        target: MediaNoteTarget,
        at_ms: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.media_notes_current_target().as_ref() != Some(&target) || !target.is_video() {
            return;
        }
        self.close_media_note_editor_stash(cx);
        let fresh = NoteDraft::new_video(at_ms, media_notes_now_ms());
        let draft = self.media_notes.take_open_draft_or(&target, fresh);
        self.open_draft_editor(target, draft, window, cx);
    }

    /// 删除一条标注：不先乐观删除，待后台确认成功后写入撤销栈并提示。
    pub(crate) fn delete_media_note(
        &mut self,
        target: MediaNoteTarget,
        note_id: String,
        cx: &mut Context<Self>,
    ) {
        match self.enqueue_delete_media_note(target, note_id) {
            Ok(_) => cx.notify(),
            Err(DeleteMediaNoteError::SwitchInFlight) => {
                self.notify_important(
                    "media-note-switch",
                    crate::i18n::t("标注未删除"),
                    crate::i18n::t("正在切换储存库，请稍候再操作标注").to_string(),
                    true,
                    None,
                );
                cx.notify();
            }
            Err(_) => {}
        }
    }

    /// 删除标注的共享入队入口：GPUI 面板与页内浮层共用同一串行队列与恢复语义。
    pub(crate) fn enqueue_delete_media_note(
        &mut self,
        target: MediaNoteTarget,
        note_id: String,
    ) -> std::result::Result<u64, DeleteMediaNoteError> {
        if self.media_notes_current_target().as_ref() != Some(&target) {
            return Err(DeleteMediaNoteError::NotCurrent);
        }
        if self.media_notes.library_switch_in_flight {
            return Err(DeleteMediaNoteError::SwitchInFlight);
        }
        // 同一记录已有删除在途时忽略连点，避免重复入队/重复撤销项。
        if self.media_notes.pending_ops.iter().any(|pending| {
            matches!(
                &pending.op,
                MediaNotesJobOp::Delete { target: queued_target, note_id: queued_id }
                    if queued_target == &target && queued_id == &note_id
            )
        }) {
            return Err(DeleteMediaNoteError::Duplicate);
        }
        let Some(item) = self.media_notes_item(target.item_id()).cloned() else {
            return Err(DeleteMediaNoteError::MissingItem);
        };
        if !media_note_target_has_note(&target, &item, &note_id) {
            return Err(DeleteMediaNoteError::MissingNote);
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
        let request_id = self.enqueue_media_note_op(
            item_id,
            target.clone(),
            MediaNotesJobOp::Delete {
                target,
                note_id,
            },
            recovery,
        );
        Ok(request_id)
    }

    /// 切换标注面板开合（收起时一并收起编辑框但保留草稿）。
    pub(crate) fn toggle_media_notes_panel(
        &mut self,
        target: MediaNoteTarget,
        cx: &mut Context<Self>,
    ) {
        if self.media_notes_current_target().as_ref() != Some(&target) {
            return;
        }
        let lightbox_target = target.is_video()
            && self
                .video
                .lightbox
                .as_ref()
                .is_some_and(|(item_id, video_id)| {
                    item_id == target.item_id() && Some(video_id.as_str()) == target.video_id()
                });
        if lightbox_target
            && self.media_notes.panel_target.as_ref() != Some(&target)
            && let Err(reason) = self.media_notes_video_ready_error(&target)
        {
            self.notify_video_not_ready(&reason);
            cx.notify();
            return;
        }
        self.close_media_note_editor_stash(cx);
        self.media_notes.reset_video_overlay_runtime();
        if self.media_notes.panel_target.as_ref() == Some(&target) {
            self.media_notes.panel_target = None;
        } else {
            self.media_notes.panel_bounds.set(None);
            self.media_notes.panel_target = Some(target);
        }
        self.sync_video_notes_overlay();
        cx.notify();
    }

    /// Esc 收起面板（草稿保留；编辑框由更早的按键分支处理）。
    pub(crate) fn close_media_notes_panel(&mut self, cx: &mut Context<Self>) -> bool {
        let had = self.media_notes.panel_target.take().is_some();
        self.media_notes.reset_video_overlay_runtime();
        self.sync_video_notes_overlay();
        if had {
            self.media_notes.panel_bounds.set(None);
            cx.notify();
        }
        had
    }

    /// 选中面板记录 / 图上编号点：图片只高亮，视频暂停并跳回该时间点。
    pub(crate) fn media_notes_select_record(
        &mut self,
        target: MediaNoteTarget,
        note_id: String,
        at_ms: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        if self.media_notes_current_target().as_ref() != Some(&target) {
            return;
        }
        self.close_media_note_editor_stash(cx);
        self.media_notes
            .set_selected(&target, Some(note_id));
        if target.is_video() {
            if let Some(at_ms) = at_ms {
                self.media_notes_seek_video_to(&target, at_ms, true, cx);
            }
        }
        cx.notify();
    }
}
