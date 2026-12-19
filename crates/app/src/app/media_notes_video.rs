//! 视频笔记的播放器时钟、进度条定位、暂停捕获 ACK 与时间线跳回。

use crate::state::media_notes::*;
use crate::ui::media_notes::VideoNotesBarModel;
use crate::*;

impl AppView {
    /// 视频宿主是否已 Ready、挂载目标视频且支持内嵌命令；失败返回明确原因。
    pub(crate) fn media_notes_video_ready_error(&self, target: &MediaNoteTarget) -> std::result::Result<(), String> {
        if !target.is_video() {
            return Err(crate::i18n::t("当前不是视频目标").to_string());
        }
        if !crate::snapshot_webview::video_webview_supported() {
            return Err(crate::i18n::t("当前平台不支持内嵌视频控制").to_string());
        }
        let Some(video_id) = target.video_id() else {
            return Err(crate::i18n::t("视频目标缺少槽位标识").to_string());
        };
        if let Some(standalone) = &self.video.standalone {
            if standalone.key.strip_prefix("gallery:") == Some(target.item_id())
                && standalone.video_id == video_id
            {
                return self
                    .snapshot_webview
                    .video_ready_for_mount(&standalone.mount_id, video_id);
            }
        }
        if self
            .video
            .active_video
            .as_ref()
            .is_some_and(|(item_id, vid)| item_id == target.item_id() && vid == video_id)
        {
            return self
                .snapshot_webview
                .video_ready_for_mount(target.item_id(), video_id);
        }
        Err(crate::i18n::t("当前视频尚未准备好，请稍后再试").to_string())
    }

    pub(crate) fn notify_video_not_ready(&mut self, reason: &str) {
        self.show_notice(format!("{}：{reason}", crate::i18n::t("视频尚未就绪")));
    }

    /// 仅当视频宿主 Ready 时才下发普通暂停命令（编辑草稿/打开已有记录用，不冒充新捕获）。
    pub(crate) fn media_notes_pause_if_ready(&mut self, target: &MediaNoteTarget) {
        if target.is_video() && self.media_notes_video_ready_error(target).is_ok() {
            self.snapshot_webview.eval_video_cmd("pause");
        }
    }

    /// 播放/暂停按钮：未 Ready / 失败时明确反馈且不改状态；Ready 后转发并校准时钟。
    pub(crate) fn media_notes_toggle_play(
        &mut self,
        target: MediaNoteTarget,
        cx: &mut Context<Self>,
    ) {
        if self.media_notes_current_target().as_ref() != Some(&target) {
            return;
        }
        if let Err(reason) = self.media_notes_video_ready_error(&target) {
            self.notify_video_not_ready(&reason);
            cx.notify();
            return;
        }
        self.snapshot_webview.eval_video_cmd("toggle");
        self.media_notes.update_clock(&target, |clock| {
            clock.playing = !clock.playing;
        });
        cx.notify();
    }

    /// 跳回视频笔记时间点或点击进度轨定位：`pause=true` 时同时暂停。
    /// 未 Ready / 创建失败时禁止跳转、不更新时钟（绝不以 0 或旧时钟冒充）。
    pub(crate) fn media_notes_seek_video_to(
        &mut self,
        target: &MediaNoteTarget,
        at_ms: u64,
        pause: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.media_notes_current_target().as_ref() != Some(target) || !target.is_video() {
            return false;
        }
        if let Err(reason) = self.media_notes_video_ready_error(target) {
            self.notify_video_not_ready(&reason);
            cx.notify();
            return false;
        }
        if pause {
            self.snapshot_webview.eval_video_cmd("pause");
        }
        self.snapshot_webview.seek_video_ms(at_ms);
        self.media_notes.update_clock(target, |clock| {
            clock.current_ms = at_ms;
            if pause {
                clock.playing = false;
            }
        });
        cx.notify();
        true
    }

    /// 点击进度轨：`offset_x`/`rail_width` 已换算为 4.5px 内缩后的实际可点轨道，
    /// 换算毫秒并跳转（保持播放状态）。
    pub(crate) fn media_notes_rail_click(
        &mut self,
        target: MediaNoteTarget,
        offset_x: f32,
        rail_width: f32,
        duration_ms: u64,
        cx: &mut Context<Self>,
    ) {
        let at_ms = rail_x_to_ms(offset_x, rail_width, duration_ms);
        let _ = self.media_notes_seek_video_to(&target, at_ms, false, cx);
    }

    /// 进度轨按下：校验宿主就绪后进入拖动预览（不立即 seek，松手统一跳转）。
    pub(crate) fn video_rail_begin_drag(
        &mut self,
        target: MediaNoteTarget,
        offset_x: f32,
        rail_width: f32,
        duration_ms: u64,
        cx: &mut Context<Self>,
    ) {
        if self.media_notes_current_target().as_ref() != Some(&target) || !target.is_video() {
            return;
        }
        if let Err(reason) = self.media_notes_video_ready_error(&target) {
            self.notify_video_not_ready(&reason);
            cx.notify();
            return;
        }
        let at_ms = rail_x_to_ms(offset_x, rail_width, duration_ms);
        self.media_notes.rail_drag = Some(VideoRailDrag {
            target,
            at_ms,
        });
        cx.notify();
    }

    /// 进度轨拖动中：仅更新预览位置；松手后由 `video_rail_finish_drag` 一次性 seek。
    pub(crate) fn video_rail_drag_to(
        &mut self,
        offset_x: f32,
        rail_width: f32,
        duration_ms: u64,
        pressed: bool,
        cx: &mut Context<Self>,
    ) {
        if !pressed {
            self.video_rail_finish_drag(cx);
            return;
        }
        let current = self.media_notes_current_target();
        let Some(drag) = self.media_notes.rail_drag.as_mut() else {
            return;
        };
        if current.as_ref() != Some(&drag.target) {
            self.media_notes.rail_drag = None;
            return;
        }
        let at_ms = rail_x_to_ms(offset_x, rail_width, duration_ms);
        if drag.at_ms != at_ms {
            drag.at_ms = at_ms;
            cx.notify();
        }
    }

    /// 松手完成拖动：统一按最终预览位置执行真实 seek（保持播放状态）。
    pub(crate) fn video_rail_finish_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.media_notes.rail_drag.take() else {
            return;
        };
        if self.media_notes_current_target().as_ref() == Some(&drag.target) {
            let _ = self.media_notes_seek_video_to(&drag.target, drag.at_ms, false, cx);
        }
        cx.notify();
    }

    /// 常规进度回传（`video-progress`）：只更新对应视频时钟，绝不触发新草稿捕获。
    pub(crate) fn media_notes_on_video_progress(
        &mut self,
        target: &MediaNoteTarget,
        sec: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let _ = window;
        if !target.is_video() || !sec.is_finite() || sec < 0.0 {
            return;
        }
        let at_ms = (sec * 1000.0).round() as u64;
        self.media_notes.update_clock(target, |clock| {
            clock.current_ms = at_ms;
        });
        cx.notify();
    }

    /// 暂停捕获专用 ACK（`video-paused`）：严格校验库代次、目标与请求号；
    /// 旧请求/切换后的迟到回包忽略；真实 0 秒合法；打开草稿后不再依赖普通 progress。
    pub(crate) fn media_notes_on_video_paused(
        &mut self,
        target: &MediaNoteTarget,
        capture_id: u64,
        sec: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !target.is_video() || !sec.is_finite() || sec < 0.0 {
            return;
        }
        let context_is_target = self.media_notes_current_target().as_ref() == Some(target);
        let Some(at_ms) = self.media_notes.accept_video_pause_ack(
            target,
            capture_id,
            sec,
            context_is_target,
        ) else {
            return;
        };
        self.media_notes.update_clock(target, |clock| {
            clock.current_ms = at_ms;
            clock.playing = false;
        });
        self.open_media_video_note_at(target.clone(), at_ms, window, cx);
    }

    /// 暂停捕获等待超时：清除挂起并提示可恢复重试（不拿 0/旧时钟兜底建笔记）。
    pub(crate) fn media_notes_pen_capture_timeout(
        &mut self,
        target: MediaNoteTarget,
        capture_id: u64,
        cx: &mut Context<Self>,
    ) {
        if !self
            .media_notes
            .expire_video_pause_capture(&target, capture_id)
        {
            return;
        }
        self.show_notice(crate::i18n::t("获取暂停时间点超时，请重试").to_string());
        cx.notify();
    }

    /// 播放页实测时长回传：补齐时间线比例分母。
    pub(crate) fn media_notes_on_video_meta(
        &mut self,
        target: &MediaNoteTarget,
        duration_ms: u64,
        cx: &mut Context<Self>,
    ) {
        if !target.is_video() || duration_ms == 0 {
            return;
        }
        self.media_notes.update_clock(target, |clock| {
            clock.duration_ms = duration_ms;
        });
        cx.notify();
    }

    /// 播放/暂停状态回传（驱动播放按钮图标与编辑草稿时的暂停态）。
    pub(crate) fn media_notes_on_video_state(
        &mut self,
        target: &MediaNoteTarget,
        playing: bool,
        cx: &mut Context<Self>,
    ) {
        if !target.is_video() {
            return;
        }
        self.media_notes.update_clock(target, |clock| {
            clock.playing = playing;
        });
        cx.notify();
    }

    /// 当前视频目标的笔记控制条只读模型（预览舞台 / 正文原位视频 / 灯箱共用）。
    pub(crate) fn media_notes_video_bar_model(
        &self,
        target: &MediaNoteTarget,
        width: f32,
        fallback_duration_ms: u64,
    ) -> VideoNotesBarModel {
        let clock = self.media_notes.clock(target);
        let notes = match target {
            MediaNoteTarget::Video { item_id, video_id } => self
                .media_notes_item(item_id)
                .map(|item| notes_for_video(&item.video_notes, video_id))
                .unwrap_or_default(),
            MediaNoteTarget::Image { .. } => Vec::new(),
        };
        let duration_ms = if clock.duration_ms > 0 {
            clock.duration_ms
        } else if fallback_duration_ms > 0 {
            fallback_duration_ms
        } else {
            self.media_notes_effective_video_duration(target)
        };
        let can_edit = self.media_notes_current_target().as_ref() == Some(target);
        let playback_ready = can_edit && self.media_notes_video_ready_error(target).is_ok();
        let drag_ms = self
            .media_notes
            .rail_drag
            .as_ref()
            .filter(|drag| &drag.target == target)
            .map(|drag| drag.at_ms);
        VideoNotesBarModel {
            target: target.clone(),
            width,
            duration_ms,
            current_ms: clock.current_ms,
            playing: clock.playing,
            panel_open: self.media_notes.panel_open_for(target) && can_edit,
            notes,
            has_draft: self.media_notes.drafts.contains_key(target),
            can_edit,
            playback_ready,
            drag_ms,
        }
    }

    /// 点击时间线刻度：选中所属记录、打开面板并暂停跳回该时间点；未 Ready 禁止跳转并反馈。
    pub(crate) fn media_notes_jump_record(
        &mut self,
        target: MediaNoteTarget,
        note_id: String,
        at_ms: u64,
        cx: &mut Context<Self>,
    ) {
        if self.media_notes_current_target().as_ref() != Some(&target) {
            return;
        }
        if let Err(reason) = self.media_notes_video_ready_error(&target) {
            self.notify_video_not_ready(&reason);
            cx.notify();
            return;
        }
        self.close_media_note_editor_stash(cx);
        self.media_notes.set_selected(&target, Some(note_id));
        self.media_notes.panel_target = Some(target.clone());
        let _ = self.media_notes_seek_video_to(&target, at_ms, true, cx);
        cx.notify();
    }
}
