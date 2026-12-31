//! 视频全旅程主窗口协调动作：
//! - 跨页直达文章并续播（下载小球「查看」 / 跨页完成轻提示「直达播放」）；
//! - 全局单例播放互斥（正文内联播放 / 放大灯箱两态严禁双声）；
//! - 倍速与音量/静音跨会话持久化记忆；
//! - 删除本地视频仅保留封面；
//! - 原位视频右键菜单与 WebView IPC 事件分发。

use crate::platform::webview::{VideoIpcEvent, VideoPlayerOptions};
use crate::state::media_notes::MediaNoteTarget;
use crate::state::video::VideoState;
use crate::*;

/// 记录预览层独立视频的播放进度：同步更新 `standalone_resume` 与当前挂载态的
/// `StandaloneVideo.resume_sec`，确保万一发生真实重建挂载也不会退回旧起点。
pub(crate) fn record_standalone_progress(video_state: &mut VideoState, video_id: &str, sec: f64) {
    if !sec.is_finite() || sec < 0.0 {
        return;
    }
    let Some(video) = video_state.standalone.as_mut() else {
        return;
    };
    if video.video_id != video_id {
        return;
    }
    let key = video.key.clone();
    video.resume_sec = (sec > 0.05).then_some(sec);
    if sec <= 0.05 {
        video_state.standalone_resume.remove(&key);
    } else {
        video_state.standalone_resume.insert(key, sec);
    }
}

impl AppView {
    /// 原位视频页收到的滚轮/触控板纵向增量 → 驱动阅读正文滚动（不触发视频暂停/重载）。
    pub(crate) fn scroll_inline_reader_by(&mut self, delta_y: f32, cx: &mut Context<Self>) {
        if !delta_y.is_finite() || delta_y.abs() < 0.05 {
            return;
        }
        let dy = delta_y.clamp(-600.0, 600.0);
        let Some(tv) = self.clip_reader.as_ref().and_then(|c| c.tv_state.clone()) else {
            return;
        };
        tv.read(cx).list_state().scroll_by(px(dy));
        if let Some(clip) = &mut self.clip_reader {
            clip.note_article_scroll();
        }
        tv.update(cx, |_, cx| cx.notify());
        cx.notify();
    }

    /// 解析某视频槽位当前可打开的原网页（视频真实页优先，回退条目来源页）。
    pub(crate) fn resolve_video_source_url(
        &self,
        item_id: &str,
        video_id: &str,
    ) -> Option<String> {
        if let Some(clip) = self
            .clip_reader
            .as_ref()
            .filter(|c| c.item.as_ref().is_some_and(|i| i.id == item_id))
            && let Some(item) = clip.item.as_ref()
        {
            let v = item.effective_videos().into_iter().find(|v| v.id == video_id);
            let page = v.as_ref().map(|v| v.page_url.as_str()).unwrap_or("");
            let media = v.as_ref().and_then(|v| v.media_url.as_deref());
            if let Some(url) = crate::video_intake::video_source_page_url(
                page,
                media,
                item.source_url.as_deref(),
            ) {
                return Some(url);
            }
        }
        let source = self
            .collection
            .items
            .iter()
            .find(|i| i.id == item_id)
            .and_then(|i| i.source_url.as_deref());
        crate::video_intake::video_source_page_url("", None, source)
    }

    /// 读取持久化视频播放偏好，构造注入 HTML5 播放器的参数包。
    pub(crate) fn video_player_options(&self) -> VideoPlayerOptions {
        VideoPlayerOptions {
            volume: self.settings.video_volume.min(100),
            muted: self.settings.video_muted,
            playback_rate_x100: fullfold_core::config::settings::normalize_video_playback_rate(
                self.settings.video_playback_rate_x100,
            ),
        }
    }

    /// 持久化视频音量 / 静音 / 倍速记忆，下次打开任意视频自动沿用。
    pub(crate) fn apply_video_playback_prefs(
        &mut self,
        volume: u8,
        muted: bool,
        rate_x100: u16,
    ) {
        let vol = volume.min(100);
        let rate = fullfold_core::config::settings::normalize_video_playback_rate(rate_x100);
        if self.settings.video_volume == vol
            && self.settings.video_muted == muted
            && self.settings.video_playback_rate_x100 == rate
        {
            return;
        }
        self.settings.video_volume = vol;
        self.settings.video_muted = muted;
        self.settings.video_playback_rate_x100 = rate;
        self.save_preferences();
    }

    /// 激活正文原位播放（全软件严格互斥：关闭灯箱并切到当前视频防双声）。
    pub(crate) fn activate_inline_video(
        &mut self,
        item_id: ItemId,
        video_id: String,
        cx: &mut Context<Self>,
    ) {
        if self.video.lightbox.is_some() {
            self.teardown_current_video_lightbox();
        }
        if let Some(clip) = &mut self.clip_reader {
            clip.pending_sel = None;
            clip.toc_reset();
        }
        self.video.activate_video(item_id, video_id);
        self.refresh_video_ui(cx);
    }

    /// 跨页直达指定视频所在文章，并在加载完成后按需自动续播。
    pub(crate) fn jump_to_video_article(
        &mut self,
        item_id: ItemId,
        video_id: String,
        auto_play: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.window_controls.settings_tab.is_some() {
            self.close_settings(window, cx);
        }
        if self.welcome.is_some() {
            self.close_welcome();
        }
        if self.modal.overlay.is_some() {
            self.dismiss_preview_immediately(cx);
        }
        self.dismiss_transient_overlays();
        if self.space != AppSpace::Clips {
            self.set_space(AppSpace::Clips, window, cx);
        }
        // 下载小球/任务卡/跨页提示属于列表外入口：到达文章后把中间列表定位到对应剪藏。
        self.request_clip_reveal(&item_id);
        let already_loaded = self
            .clip_reader
            .as_ref()
            .is_some_and(|c| Self::clip_matches_loaded_item(c, &item_id));
        if already_loaded {
            if let Some(clip) = &mut self.clip_reader {
                clip.view_mode = ui::reader_pane::ReaderViewMode::Clean;
            }
            let target_vid = self.resolve_effective_video_id(&item_id, &video_id);
            if auto_play && crate::snapshot_webview::video_webview_supported() {
                self.activate_inline_video(item_id, target_vid, cx);
            } else {
                cx.notify();
            }
            return;
        }
        self.video.pending_jump_play = Some((item_id.clone(), video_id, auto_play));
        if let Some(ix) = self.collection.items.iter().position(|i| i.id == item_id) {
            self.collection.selection = vec![item_id.clone()];
            self.collection.anchor_ix = Some(ix);
            self.load_selection();
        }
        self.open_clip_in_pane(item_id, cx);
        cx.notify();
    }

    /// 正文加载提交后消费跨页直达的待续播意图。
    pub(crate) fn consume_pending_video_jump(
        &mut self,
        loaded_item_id: &str,
        cx: &mut Context<Self>,
    ) {
        let Some((target_id, vid, auto_play)) = self.video.pending_jump_play.clone() else {
            return;
        };
        if target_id != loaded_item_id {
            return;
        }
        self.video.pending_jump_play = None;
        let resolved_vid = self.resolve_effective_video_id(&target_id, &vid);
        if auto_play && crate::snapshot_webview::video_webview_supported() {
            self.activate_inline_video(target_id, resolved_vid, cx);
        }
    }

    fn resolve_effective_video_id(&self, item_id: &str, raw_vid: &str) -> String {
        if !raw_vid.trim().is_empty() {
            return raw_vid.to_string();
        }
        self.clip_reader
            .as_ref()
            .filter(|c| c.item.as_ref().is_some_and(|i| i.id == item_id))
            .and_then(|c| c.item.as_ref())
            .and_then(|i| i.effective_videos().into_iter().next())
            .map(|v| v.id)
            .unwrap_or_else(|| "v0".to_string())
    }

    /// 右键菜单「删除本地视频（仅保留封面）」确认层展示用的槽位与体积摘要：
    /// 优先取当前阅读器已加载条目（精确槽位与字节），其次已加载选中条目，最后回退摘要。
    pub(crate) fn local_video_delete_summary(&self, item_id: &str) -> (Option<String>, u64) {
        if let Some(clip) = self
            .clip_reader
            .as_ref()
            .filter(|c| c.item.as_ref().is_some_and(|i| i.id == item_id))
            && let Some(item) = clip.item.as_ref()
        {
            let dir = clip.dir.as_deref();
            if let Some((video_id, bytes)) = item.effective_videos().into_iter().find_map(|v| {
                crate::ui::reader_video::resolve_playable_video_file(
                    dir,
                    item,
                    &v,
                    clip.video.as_ref(),
                )
                .is_some()
                .then(|| (v.id.clone(), v.bytes))
            }) {
                return (Some(video_id), bytes);
            }
        }
        if let Some(item) = self
            .collection
            .sel_items
            .iter()
            .find(|item| item.id == item_id)
            && let Some(v) = item.effective_videos().into_iter().find(|v| {
                v.file.as_deref().is_some_and(|f| !f.trim().is_empty())
            })
        {
            return (Some(v.id), v.bytes);
        }
        (None, 0)
    }

    /// 删除指定本地视频本体但完整保留封面、正文与来源链接（释放磁盘空间）。
    pub(crate) fn delete_local_video_keep_poster(
        &mut self,
        item_id: ItemId,
        video_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let matches_active = self.video.active_video.as_ref().is_some_and(|(aid, avid)| {
            aid == &item_id
                && video_id
                    .as_deref()
                    .is_none_or(|v| v.is_empty() || v == avid)
        });
        if matches_active {
            if self.video.lightbox.is_some() {
                self.teardown_current_video_lightbox();
            }
            self.video.deactivate_video();
        }
        self.bg.send(Job::DeleteVideoFile {
            id: item_id,
            video_id,
        });
        self.refresh_video_ui(cx);
    }

    /// 单帖多视频：一键下载当前文章内全部尚未落盘的视频。
    pub(crate) fn download_all_videos_in_current_clip(&mut self, cx: &mut Context<Self>) {
        let targets: Vec<(ItemId, String)> = self
            .clip_reader
            .as_ref()
            .and_then(|clip| {
                let item = clip.item.as_ref()?;
                let dir = clip.dir.as_deref();
                let list = item
                    .effective_videos()
                    .into_iter()
                    .filter(|v| {
                        crate::ui::reader_video::resolve_playable_video_file(
                            dir,
                            item,
                            v,
                            clip.video.as_ref(),
                        )
                        .is_none()
                    })
                    .map(|v| (item.id.clone(), v.id))
                    .collect();
                Some(list)
            })
            .unwrap_or_default();
        if targets.is_empty() {
            self.show_notice(crate::i18n::t("本帖视频已全部保存在本地").into());
            cx.notify();
            return;
        }
        for (item_id, vid) in targets {
            self.start_video_download_at(item_id, Some(vid), false, false, cx);
        }
    }

    /// 打开阅读器原位视频块的统一右键 / `···` 菜单。
    pub(crate) fn open_inline_video_context_menu(
        &mut self,
        item_id: ItemId,
        video_id: String,
        is_first_video: bool,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let mut ready = false;
        let mut file_path = None;
        let mut source_url = None;
        let mut bytes = 0u64;
        if let Some(clip) = self
            .clip_reader
            .as_ref()
            .filter(|c| c.item.as_ref().is_some_and(|i| i.id == item_id))
            && let Some(item) = clip.item.as_ref()
        {
            source_url = item.source_url.clone();
            if let Some(v) = item.effective_videos().into_iter().find(|v| v.id == video_id) {
                if !v.page_url.trim().is_empty() {
                    source_url = Some(v.page_url.clone());
                }
                bytes = v.bytes;
                file_path = crate::ui::reader_video::resolve_playable_video_file(
                    clip.dir.as_deref(),
                    item,
                    &v,
                    clip.video.as_ref(),
                );
                ready = file_path.is_some();
            }
        }
        self.show_context_menu(ContextMenu {
            kind: ContextMenuKind::InlineVideo {
                item_id,
                video_id,
                is_first_video,
                ready,
                file_path,
                source_url,
                bytes,
            },
            pos,
        });
        cx.notify();
    }

    /// 统一处理主窗口内嵌视频播放页发来的全部 IPC 事件。
    pub(crate) fn handle_video_ipc_event(
        &mut self,
        event: VideoIpcEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(&event, VideoIpcEvent::Ready { .. }) {
            // 宿主已记录脚本就绪；通知界面刷新按钮可用态与就绪提示。
            cx.notify();
            return;
        }
        let event_video_id = match &event {
            VideoIpcEvent::Progress { video_id, .. }
            | VideoIpcEvent::Meta { video_id, .. }
            | VideoIpcEvent::ToggleLightbox { video_id, .. }
            | VideoIpcEvent::ContextMenu { video_id, .. }
            | VideoIpcEvent::State { video_id, .. }
            | VideoIpcEvent::Ended { video_id, .. }
            | VideoIpcEvent::Paused { video_id, .. }
            | VideoIpcEvent::Scroll { video_id, .. }
            | VideoIpcEvent::NoteAdd { video_id, .. }
            | VideoIpcEvent::NoteUpdate { video_id, .. }
            | VideoIpcEvent::NoteDelete { video_id, .. }
            | VideoIpcEvent::NoteStash { video_id, .. }
            | VideoIpcEvent::NoteFlush { video_id, .. }
            | VideoIpcEvent::NoteClose { video_id }
            | VideoIpcEvent::NoteJump { video_id, .. }
            | VideoIpcEvent::NoteEditing { video_id, .. } => Some(video_id.as_str()),
            _ => None,
        };
        let standalone_match = event_video_id.is_some_and(|vid| {
            self.video
                .standalone
                .as_ref()
                .is_some_and(|video| video.video_id == vid)
        });
        let standalone_target = self.video.standalone.as_ref().and_then(|video| {
            video
                .key
                .strip_prefix("gallery:")
                .map(|item_id| MediaNoteTarget::video(item_id.to_string(), video.video_id.clone()))
        });
        if standalone_match {
            match event {
                VideoIpcEvent::Progress { video_id, sec } => {
                    // 同步更新 `standalone.resume_sec` 与 `standalone_resume`，确保真正重建时从最新进度续播。
                    record_standalone_progress(&mut self.video, &video_id, sec);
                    if let Some(target) = standalone_target {
                        self.media_notes_on_video_progress(&target, sec, window, cx);
                    }
                    return;
                }
                VideoIpcEvent::Meta {
                    width,
                    height,
                    duration_ms,
                    ..
                } => {
                    if let Some(video) = self.video.standalone.as_mut() {
                        if width > 0 && height > 0 {
                            video.width = width;
                            video.height = height;
                        }
                    }
                    if let Some(target) = standalone_target {
                        self.media_notes_on_video_meta(&target, duration_ms, cx);
                    }
                    cx.notify();
                    return;
                }
                VideoIpcEvent::State { playing, .. } => {
                    if let Some(target) = standalone_target {
                        self.media_notes_on_video_state(&target, playing, cx);
                    }
                    return;
                }
                VideoIpcEvent::Paused { video_id, capture_id, sec } => {
                    record_standalone_progress(&mut self.video, &video_id, sec);
                    if let Some(target) = standalone_target {
                        self.media_notes_on_video_paused(&target, capture_id, sec, window, cx);
                    }
                    return;
                }
                VideoIpcEvent::Ended { .. } => {
                    return;
                }
                VideoIpcEvent::ToggleLightbox { .. } | VideoIpcEvent::ContextMenu { .. } => {
                    return;
                }
                VideoIpcEvent::Scroll { .. } => {
                    // 独立预览播放器不驱动正文滚动（滚轮由预览层自身约定处理）。
                    return;
                }
                VideoIpcEvent::NoteAdd { .. }
                | VideoIpcEvent::NoteUpdate { .. }
                | VideoIpcEvent::NoteDelete { .. }
                | VideoIpcEvent::NoteStash { .. }
                | VideoIpcEvent::NoteFlush { .. }
                | VideoIpcEvent::NoteClose { .. }
                | VideoIpcEvent::NoteJump { .. }
                | VideoIpcEvent::NoteEditing { .. } => {
                    // 页内标注浮层只服务主窗口视频放大灯箱；独立预览忽略。
                    return;
                }
                _ => {}
            }
        }
        if self.video.standalone.is_some()
            && matches!(&event, VideoIpcEvent::CloseLightbox { .. })
        {
            return;
        }
        match event {
            VideoIpcEvent::Ready { .. } => {}
            VideoIpcEvent::NoteAdd { .. }
            | VideoIpcEvent::NoteUpdate { .. }
            | VideoIpcEvent::NoteDelete { .. }
            | VideoIpcEvent::NoteStash { .. }
            | VideoIpcEvent::NoteFlush { .. }
            | VideoIpcEvent::NoteClose { .. }
            | VideoIpcEvent::NoteJump { .. }
            | VideoIpcEvent::NoteEditing { .. } => {
                self.handle_video_note_ipc(event, window, cx);
            }
            VideoIpcEvent::Scroll { video_id, delta_y } => {
                if self.video.lightbox.is_none()
                    && self
                        .video
                        .active_video
                        .as_ref()
                        .is_some_and(|(_, vid)| vid == &video_id)
                {
                    self.scroll_inline_reader_by(delta_y, cx);
                }
            }
            VideoIpcEvent::Progress { video_id, sec } => {
                self.video.record_progress(&video_id, sec);
                if let Some(target) = self
                    .video
                    .active_video
                    .as_ref()
                    .filter(|(_, vid)| vid == &video_id)
                    .map(|(item_id, vid)| MediaNoteTarget::video(item_id.clone(), vid.clone()))
                {
                    self.video.playback_sec = sec;
                    self.media_notes_on_video_progress(&target, sec, window, cx);
                    self.refresh_video_ui(cx);
                }
            }
            VideoIpcEvent::Meta {
                video_id,
                width,
                height,
                duration_ms,
            } => {
                if let Some((item_id, vid)) = self
                    .video
                    .active_video
                    .as_ref()
                    .filter(|(_, vid)| vid == &video_id)
                    .cloned()
                {
                    let prev = self
                        .video
                        .probed_dims
                        .insert((item_id.clone(), video_id.clone()), (width, height));
                    if duration_ms > 0 {
                        self.video.playback_duration_ms = duration_ms;
                    }
                    self.media_notes_on_video_meta(
                        &MediaNoteTarget::video(item_id, vid),
                        duration_ms,
                        cx,
                    );
                    if prev != Some((width, height)) || duration_ms > 0 {
                        self.notify_reader_text_view(cx);
                    }
                    cx.notify();
                }
            }
            VideoIpcEvent::State { video_id, playing } => {
                if let Some(target) = self
                    .video
                    .active_video
                    .as_ref()
                    .filter(|(_, vid)| vid == &video_id)
                    .map(|(item_id, vid)| MediaNoteTarget::video(item_id.clone(), vid.clone()))
                {
                    self.video.playback_playing = playing;
                    self.media_notes_on_video_state(&target, playing, cx);
                    self.refresh_video_ui(cx);
                }
            }
            VideoIpcEvent::Ended { .. } => {}
            VideoIpcEvent::Paused {
                video_id,
                capture_id,
                sec,
            } => {
                self.video.record_progress(&video_id, sec);
                if let Some(target) = self
                    .video
                    .active_video
                    .as_ref()
                    .filter(|(_, vid)| vid == &video_id)
                    .map(|(item_id, vid)| MediaNoteTarget::video(item_id.clone(), vid.clone()))
                {
                    self.media_notes_on_video_paused(&target, capture_id, sec, window, cx);
                }
            }
            VideoIpcEvent::Prefs {
                volume,
                muted,
                rate_x100,
            } => {
                self.apply_video_playback_prefs(volume, muted, rate_x100);
                self.refresh_video_ui(cx);
            }
            VideoIpcEvent::ToggleLightbox { video_id, sec } => {
                if self.video.lightbox.is_some() {
                    self.close_video_lightbox(Some(sec), cx);
                } else if let Some((item_id, _)) = self
                    .video
                    .active_video
                    .as_ref()
                    .filter(|(_, vid)| vid == &video_id)
                    .cloned()
                {
                    self.open_video_lightbox(item_id, video_id, Some(sec), cx);
                }
            }
            VideoIpcEvent::CloseLightbox { sec, .. } => {
                self.close_video_lightbox(Some(sec), cx);
            }
            VideoIpcEvent::ContextMenu { video_id, x, y } => {
                if let Some((item_id, _)) = self
                    .video
                    .active_video
                    .as_ref()
                    .filter(|(_, vid)| vid == &video_id)
                    .cloned()
                {
                    let probe = self.video.video_rect_probe.get();
                    let pos = point(px(probe.origin.0 + x), px(probe.origin.1 + y));
                    let is_first = self
                        .clip_reader
                        .as_ref()
                        .and_then(|c| c.item.as_ref())
                        .and_then(|i| i.effective_videos().into_iter().next())
                        .is_some_and(|v| v.id == video_id);
                    self.open_inline_video_context_menu(item_id, video_id, is_first, pos, cx);
                }
            }
        }
    }
}
