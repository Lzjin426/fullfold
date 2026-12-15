//! 视频全旅程主窗口协调动作：
//! - 跨页直达文章并续播（下载小球「查看」 / 跨页完成轻提示「直达播放」 / 悬浮小窗「回原文」）；
//! - 全局单例播放互斥（正文内联播放 / 放大灯箱 / 独立置顶悬浮小窗三态严禁双声）；
//! - 倍速与音量/静音跨会话持久化记忆；
//! - 删除本地视频仅保留封面；
//! - 原位视频右键菜单与 WebView IPC 事件分发。

use crate::platform::webview::{VideoIpcEvent, VideoPlayerMode, VideoPlayerOptions};
use crate::*;

impl AppView {
    /// 读取持久化视频播放偏好，构造注入 HTML5 播放器的参数包。
    pub(crate) fn video_player_options(&self, mode: VideoPlayerMode) -> VideoPlayerOptions {
        VideoPlayerOptions {
            mode,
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

    /// 激活正文原位播放（全软件严格互斥：若独立悬浮小窗正在播放，先自动关闭小窗防双声）。
    pub(crate) fn activate_inline_video(
        &mut self,
        item_id: ItemId,
        video_id: String,
        cx: &mut Context<Self>,
    ) {
        #[cfg(not(target_family = "wasm"))]
        self.close_video_pip_window(cx);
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

    /// 正文加载提交后消费跨页直达 / 悬浮窗回原文的待续播意图。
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

    /// 打开独立置顶悬浮小窗（PiP）：自动卸载正文内联与灯箱 WebView，绝不双声。
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn open_video_pip(
        &mut self,
        item_id: ItemId,
        video_id: String,
        sec: Option<f64>,
        autoplay: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(s) = sec.filter(|s| s.is_finite() && *s >= 0.0) {
            self.video.record_progress_for(&item_id, &video_id, s);
        }
        self.close_video_pip_window(cx);
        self.video.lightbox = None;
        self.video.deactivate_video();

        let Some(clip) = self
            .clip_reader
            .as_ref()
            .filter(|c| c.item.as_ref().is_some_and(|i| i.id == item_id))
        else {
            self.show_notice(crate::i18n::t("请先在阅读器中打开视频再启用悬浮小窗").into());
            cx.notify();
            return;
        };
        let Some(item) = clip.item.as_ref() else {
            return;
        };
        let Some(video) = item
            .effective_videos()
            .into_iter()
            .find(|v| v.id == video_id)
        else {
            return;
        };
        let Some(abs_file) = crate::ui::reader_video::resolve_playable_video_file(
            clip.dir.as_deref(),
            item,
            &video,
            clip.video.as_ref(),
        ) else {
            self.show_notice(crate::i18n::t("视频尚未下载到本地，下载后可开启悬浮小窗").into());
            cx.notify();
            return;
        };
        let Some(files_root) = crate::ui::reader_video::files_root_for_video_file(
            clip.dir.as_deref(),
            &abs_file,
        ) else {
            return;
        };
        let resume = self
            .video
            .resume_sec
            .get(&(item_id.clone(), video_id.clone()))
            .copied()
            .filter(|s| *s > 0.05);
        let Some(video_page) = crate::snapshot_webview::video_page_for(
            &video.id,
            &item.title,
            video.poster.as_deref(),
            &abs_file,
            &files_root,
            autoplay,
            resume,
            video.is_gif,
        ) else {
            return;
        };
        let (w, h, poster_path, title) = self.resolve_video_visual_meta(&item_id, &video_id);
        let spec = crate::platform::video_pip::PipLaunchSpec {
            item_id: item_id.clone(),
            video_id: video_id.clone(),
            title,
            files_root,
            video_page,
            video_options: self.video_player_options(VideoPlayerMode::Pip),
            width: w,
            height: h,
            poster_path,
        };
        let weak = cx.weak_entity();
        let main_handle = window.window_handle();
        match crate::platform::video_pip::open_pip_window(spec, weak, main_handle, cx) {
            Ok(handle) => {
                self.video.pip = Some(handle);
                self.notify_reader_text_view(cx);
                cx.notify();
            }
            Err(err) => {
                self.show_notice(err);
                cx.notify();
            }
        }
    }

    #[cfg(target_family = "wasm")]
    pub(crate) fn open_video_pip(
        &mut self,
        _item_id: ItemId,
        _video_id: String,
        _sec: Option<f64>,
        _autoplay: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_notice(crate::i18n::t("网页演示版不支持独立悬浮小窗").into());
        cx.notify();
    }

    /// 关闭当前活跃的独立悬浮小窗（如有）。
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn close_video_pip_window(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.video.pip.take() {
            let _ = handle.window.update(cx, |_, win, _| {
                win.remove_window();
            });
            self.notify_reader_text_view(cx);
        }
    }

    /// 从独立悬浮小窗收回正文原位续播（不重头播、不双声）。
    pub(crate) fn recall_video_from_pip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((item_id, video_id)) = self
            .video
            .pip
            .as_ref()
            .map(|p| (p.item_id.clone(), p.video_id.clone()))
        else {
            return;
        };
        #[cfg(not(target_family = "wasm"))]
        self.close_video_pip_window(cx);
        self.jump_to_video_article(item_id, video_id, true, window, cx);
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
        #[cfg(not(target_family = "wasm"))]
        if self.video.pip.as_ref().is_some_and(|p| {
            p.item_id == item_id
                && video_id
                    .as_deref()
                    .is_none_or(|v| v.is_empty() || v == p.video_id)
        }) {
            self.close_video_pip_window(cx);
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
            VideoIpcEvent::OpenPip {
                video_id,
                sec,
                playing,
            } => {
                if let Some((item_id, _)) = self
                    .video
                    .active_video
                    .as_ref()
                    .filter(|(_, vid)| vid == &video_id)
                    .cloned()
                {
                    self.open_video_pip(item_id, video_id, Some(sec), playing, window, cx);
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
            VideoIpcEvent::PipReturn { .. }
            | VideoIpcEvent::PipClose { .. }
            | VideoIpcEvent::PipMove { .. }
            | VideoIpcEvent::PipResize { .. } => {}
        }
    }
}
