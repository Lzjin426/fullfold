//! 视频全旅程主窗口协调动作：
//! - 跨页直达文章并续播（下载小球「查看」 / 跨页完成轻提示「直达播放」）；
//! - 全局单例播放互斥（正文内联播放 / 放大灯箱两态严禁双声）；
//! - 倍速与音量/静音跨会话持久化记忆；
//! - 删除本地视频仅保留封面；
//! - 原位视频右键菜单与 WebView IPC 事件分发。

use crate::platform::webview::{VideoIpcEvent, VideoPlayerOptions};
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
        self.video.lightbox = None;
        if let Some(clip) = &mut self.clip_reader {
            clip.pending_sel = None;
            clip.sel_popover_pos = None;
            clip.toc_pinned = false;
            clip.toc_hovered = false;
        }
        self.video.activate_video(item_id, video_id);
        self.notify_reader_text_view(cx);
        cx.notify();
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
        self.dismiss_transient_overlays();
        if self.space != AppSpace::Clips {
            self.set_space(AppSpace::Clips, window, cx);
        }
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
            self.video.deactivate_video();
            self.video.lightbox = None;
        }
        self.bg.send(Job::DeleteVideoFile {
            id: item_id,
            video_id,
        });
        cx.notify();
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
        cx: &mut Context<Self>,
    ) {
        let event_video_id = match &event {
            VideoIpcEvent::Progress { video_id, .. }
            | VideoIpcEvent::Meta { video_id, .. }
            | VideoIpcEvent::ToggleLightbox { video_id, .. }
            | VideoIpcEvent::ContextMenu { video_id, .. }
            | VideoIpcEvent::Error { video_id, .. }
            | VideoIpcEvent::PlaybackState { video_id, .. } => Some(video_id.as_str()),
            _ => None,
        };
        let standalone_match = event_video_id.is_some_and(|vid| {
            self.video
                .standalone
                .as_ref()
                .is_some_and(|video| video.video_id == vid)
        });
        if standalone_match {
            match event {
                VideoIpcEvent::Progress { video_id, sec } => {
                    // 同步更新 `standalone.resume_sec` 与 `standalone_resume`，确保真正重建时从最新进度续播。
                    record_standalone_progress(&mut self.video, &video_id, sec);
                    return;
                }
                VideoIpcEvent::Meta { width, height, .. } => {
                    if let Some(video) = self.video.standalone.as_mut() {
                        if width > 0 && height > 0 {
                            video.width = width;
                            video.height = height;
                        }
                    }
                    cx.notify();
                    return;
                }
                VideoIpcEvent::ToggleLightbox { .. }
                | VideoIpcEvent::ContextMenu { .. }
                | VideoIpcEvent::Error { .. } => {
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
            VideoIpcEvent::Progress { video_id, sec } => {
                self.video.record_progress(&video_id, sec);
            }
            VideoIpcEvent::Meta {
                video_id,
                width,
                height,
                ..
            } => {
                if let Some((item_id, _)) = self
                    .video
                    .active_video
                    .as_ref()
                    .filter(|(_, vid)| vid == &video_id)
                    .cloned()
                {
                    let prev = self
                        .video
                        .probed_dims
                        .insert((item_id, video_id), (width, height));
                    if prev != Some((width, height)) {
                        self.notify_reader_text_view(cx);
                        cx.notify();
                    }
                }
            }
            VideoIpcEvent::Prefs {
                volume,
                muted,
                rate_x100,
            } => {
                self.apply_video_playback_prefs(volume, muted, rate_x100);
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
            VideoIpcEvent::Error { video_id, .. } => {
                // 错误只归属当前活跃的那次在线播放：已卸载、已切条目/视频或迟到回调一律丢弃，
                // 重试由错误卡片重新激活在线播放，绝不转成下载。
                let active = self
                    .video
                    .active_video
                    .as_ref()
                    .filter(|(_, vid)| vid == &video_id)
                    .cloned();
                if let Some((item_id, _)) = active
                    && self.clip_reader.as_ref().is_some_and(|clip| {
                        Self::clip_matches_loaded_item(clip, &item_id)
                            && clip.view_mode == ui::reader_pane::ReaderViewMode::Clean
                    })
                {
                    // 失败灯箱先退出，错误卡片回到正文原位展示（重试/原网页/下载入口可见）。
                    self.video.clear_lightbox_for(&item_id, &video_id);
                    let network_blocked = self.snapshot_webview.take_remote_media_failure().is_some();
                    let message = crate::i18n::t(crate::ui::reader_video_online::online_error_message(
                        network_blocked,
                    ))
                    .to_string();
                    self.video
                        .set_inline_play_error_online(item_id, video_id, message);
                    self.notify_reader_text_view(cx);
                    cx.notify();
                }
            }
            VideoIpcEvent::PlaybackState { video_id, paused } => {
                if self
                    .video
                    .active_video
                    .as_ref()
                    .is_some_and(|(_, vid)| vid == &video_id)
                {
                    self.video.record_playback_state(&video_id, paused);
                }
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
