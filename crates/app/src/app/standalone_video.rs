//! 预览层独立视频（Gallery 视频 / 外部文件夹视频 / Apple 照片视频）的原生 WebView 协调。
//!
//! 与阅读器原位视频共用同一个 WebView 单例与播放页；这里只负责遮挡判定、
//! 视频页组装与创建/冻结回调。UI 舞台与状态机在 `ui/video/preview_stage.rs`。

use crate::state::video::StandaloneVideo;
use crate::*;

/// 组装预览层独立视频的 `VideoPage`。
///
/// 遮挡状态只影响原生宿主显隐与 `pause_video_js` 暂停脚本，绝不进入页面规格
/// （尤其不能改 `autoplay`），否则 `SnapshotHost` 的 `mounted_video` 比较会触发整页重载并丢失进度。
/// `native_controls` 仅在主图库视频快看由宿主笔记时间轴接管时为 false，其余入口保持 true。
pub(crate) fn standalone_video_page(
    standalone: &StandaloneVideo,
    _occluded: bool,
    probe_ready: bool,
    native_controls: bool,
) -> Option<crate::snapshot_webview::VideoPage> {
    if !probe_ready {
        return None;
    }
    let mut page = crate::snapshot_webview::video_page_for(
        &standalone.video_id,
        &standalone.title,
        standalone.poster_cover.as_deref(),
        &standalone.file,
        &standalone.files_root,
        standalone.autoplay,
        standalone.resume_sec,
        false,
    )?;
    page.native_controls = native_controls;
    Some(page)
}

impl AppView {
    /// 预览层独立视频的遮挡判定：只有预览本身可见且无弹窗/菜单/搜索/提示遮挡时才显示。
    pub(crate) fn should_show_standalone_webview(&self) -> bool {
        if self.apple_display_unverified() {
            return false;
        }
        if !self
            .modal
            .overlay
            .as_ref()
            .is_some_and(|ov| !ov.closing)
        {
            return false;
        }
        let input = crate::snapshot_webview::OcclusionInput {
            space_clips: true,
            mode_snapshot: false,
            mode_video: true,
            loading: false,
            has_error: false,
            has_snapshot: false,
            is_article: false,
            is_video: true,
            welcome: self.welcome.is_some(),
            settings: self.window_controls.settings_tab.is_some(),
            quiet_dialog: self.quiet_integration.quiet_dialog.is_some(),
            dialog: self.modal.dialog.is_some() || self.video.close_guard_open,
            overlay: false,
            reader: self.reader.is_some(),
            drag: self.interaction.drag_count > 0,
            context_menu: self.navigation.context_menu.is_some(),
            popup: self.navigation.popup.is_some(),
            typography: false,
            bottom_folder: false,
            notices: !self.notices.cards.is_empty(),
            clipboard_prompt: self.clipboard_prompt.prompt.is_some(),
            pair_prompt: self.pair_prompt.is_some(),
            inspector_popover: self.navigation.inspector_popover.is_some(),
            image_pick: self.clip_images.pick.is_some(),
            recapture_dialog: !self.modal.recapture_queue.is_empty(),
            quiet_repo_picker: self.quiet.repo_picker.is_some(),
            obsidian_picker: self.quiet.obsidian_picker.is_some(),
            hover_tip: false,
            selection_popover: false,
            image_preview: self.modal.image_preview.is_some(),
            search_panel: self.navigation.search_panel.is_some(),
            archive_confirm: false,
            quiet_versions: self.quiet_integration.quiet_versions.is_some(),
            find_bar: false,
            toc_open: false,
            anno_overlay: false,
        };
        crate::snapshot_webview::should_show_webview(&input)
    }

    /// 当前视频快看是否处于「主图库 · 快看 · 可编辑时间点笔记」分支。
    /// 仅此分支由宿主笔记条承担播放/暂停/seek（走既有入口），网页原生 controls 隐藏。
    pub(crate) fn quicklook_video_uses_host_timeline(&self) -> bool {
        let ov = self.modal.overlay.as_ref();
        let note_target = ov.and_then(|ov| self.preview_media_note_target(ov.index));
        crate::state::media_notes::quicklook_host_timeline_branch(
            crate::snapshot_webview::video_webview_supported(),
            ov.is_some_and(|ov| ov.closing),
            ov.map(|ov| ov.mode),
            ov.map(|ov| ov.source),
            note_target.is_some(),
            note_target
                .as_ref()
                .is_some_and(|target| self.media_notes_current_target().as_ref() == Some(target)),
        )
    }

    /// 彻底停止并卸载预览层独立视频：先暂停内嵌播放器停声，再销毁 WebView、清空状态。
    pub(crate) fn stop_standalone_playback(&mut self) {
        if self.video.standalone.is_none() {
            return;
        }
        self.snapshot_webview.pause_video();
        self.snapshot_webview.destroy();
        self.video.deactivate_standalone();
    }

    /// 预览层独立视频（Gallery / 外部仓库文件夹 / Apple 照片）复用同一个原生 WebView 单例。
    pub(super) fn sync_standalone_webview(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(standalone) = self.video.standalone.clone() else {
            return false;
        };
        if self.current_preview_video_key().as_deref() != Some(standalone.key.as_str()) {
            self.stop_standalone_playback();
            return false;
        }
        let probe = self.video.video_rect_probe.get();
        let probe_ready = probe.size.0 >= 2.0 && probe.size.1 >= 2.0 && probe.paint_gen > 0;
        let occluded = !self.should_show_standalone_webview();
        // 遮挡只走宿主暂停脚本，不改 VideoPage；遮挡消失后保持已挂载/当前进度，不整页重载。
        // 仅主图库视频快看由宿主笔记时间轴接管控制时隐藏网页原生 controls，避免双时间轴。
        let native_controls = !self.quicklook_video_uses_host_timeline();
        let page = standalone_video_page(&standalone, occluded, probe_ready, native_controls);
        let (x, y, w, h, scale) = if let Some((ox, oy, sw, sh, sc)) = page.as_ref().map(|_| {
            (
                probe.origin.0,
                probe.origin.1,
                probe.size.0,
                probe.size.1,
                probe.scale,
            )
        }) {
            (ox, oy, sw, sh, sc)
        } else {
            self.snapshot_webview.viewport_sink().get()
        };
        let overlay_excludes = self.media_notes_overlay_exclude_rects();
        let clip_rects = page.as_ref().map(|_| {
            let keep = crate::platform::webview::LogicalRect::new(x, y, w, h);
            crate::platform::webview::subtract_logical_rects(keep, &overlay_excludes)
                .into_iter()
                .map(|r| (r.x as f64, r.y as f64, r.w as f64, r.h as f64))
                .collect::<Vec<_>>()
        });
        let frame = crate::snapshot_webview::SnapshotFrame {
            mode_snapshot: false,
            video: page,
            occluded,
            destroy: false,
            item_id: standalone.mount_id.clone(),
            files_root: standalone.files_root.clone(),
            source_url: None,
            allowed_file: Some(standalone.file.clone()),
            origin: (x as f64, y as f64),
            size: (w as f64, h as f64),
            scale: if scale > 0.0 { scale } else { 1.0 },
            clip_rects,
            release_focus: self.modal.image_preview.is_some(),
        };
        let canvas = self.palette.canvas.to_rgb();
        self.snapshot_webview.set_backdrop_color((
            (canvas.r * 255.0).round() as u8,
            (canvas.g * 255.0).round() as u8,
            (canvas.b * 255.0).round() as u8,
        ));
        self.snapshot_webview
            .set_video_options(self.video_player_options());
        let actions = self.snapshot_webview.sync(&frame);
        if let Some(job) = actions.create {
            let generation = job.generation;
            cx.spawn_in(
                window,
                async move |this: gpui_kit::WeakEntity<AppView>,
                            cx: &mut gpui_kit::AsyncWindowContext| {
                    let prepared = this.update_in(cx, |this, window, cx| {
                        if !this.snapshot_webview.create_is_current(generation, &job.item_id) {
                            return None;
                        }
                        match crate::snapshot_webview::current_raw(window) {
                            Some(raw) => Some(raw),
                            None => {
                                this.snapshot_webview.fail(
                                    generation,
                                    crate::i18n::t("无法获取原生窗口句柄").to_string(),
                                );
                                cx.notify();
                                None
                            }
                        }
                    });
                    let Ok(Some(raw)) = prepared else {
                        return;
                    };
                    let built = crate::snapshot_webview::create(raw, &job);
                    let _ = this.update(cx, |this, cx| {
                        match built {
                            Ok(live) => this
                                .snapshot_webview
                                .install(generation, live, &job.item_id),
                            Err(err) => this.snapshot_webview.fail(generation, err),
                        }
                        cx.notify();
                    });
                },
            )
            .detach();
        }
        if let Some(freeze_job) = actions.freeze {
            let generation = freeze_job.generation;
            let item_id = freeze_job.item_id;
            let timeout_tx = freeze_job.timeout_tx;
            let rx = freeze_job.rx;
            cx.spawn(async move |_this, cx: &mut gpui_kit::AsyncApp| {
                cx.background_executor()
                    .timer(crate::snapshot_webview::FREEZE_CAPTURE_TIMEOUT)
                    .await;
                let _ = timeout_tx.try_send(crate::snapshot_webview::FreezeOutcome::TimedOut);
            })
            .detach();
            cx.spawn(
                async move |this: gpui_kit::WeakEntity<AppView>, cx: &mut gpui_kit::AsyncApp| {
                    let outcome = rx
                        .recv()
                        .await
                        .unwrap_or(crate::snapshot_webview::FreezeOutcome::TimedOut);
                    let _ = this.update(cx, |this, cx| {
                        if this
                            .snapshot_webview
                            .finish_freeze(generation, &item_id, outcome)
                        {
                            cx.notify();
                        }
                    });
                },
            )
            .detach();
        }
        actions.request_next_frame || !probe_ready
    }

}
