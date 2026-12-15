//! Main-window video download & local-file cleanup background message handlers.

use crate::*;

impl AppView {
    /// 新下载开始时同步登记到右下角 38px 磨砂安静进度小球。
    pub(crate) fn register_orb_download(
        &mut self,
        id: &ItemId,
        key_video_id: &str,
        is_first_video: bool,
        expected: Option<u64>,
    ) {
        let title = self
            .clip_reader
            .as_ref()
            .filter(|c| c.item.as_ref().is_some_and(|i| &i.id == id))
            .and_then(|c| c.item.as_ref())
            .map(|i| i.title.clone())
            .or_else(|| {
                self.collection
                    .items
                    .iter()
                    .find(|i| &i.id == id)
                    .map(|i| i.title.clone())
            })
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| crate::i18n::t("视频").to_string());
        self.video.orb.start_task(
            id.clone(),
            key_video_id.to_string(),
            title,
            is_first_video,
            expected,
            Instant::now(),
        );
    }

    /// 消费后台视频下载进度消息并同步小球状态。
    pub(crate) fn handle_video_download_progress(
        &mut self,
        id: ItemId,
        video_id: String,
        phase: &'static str,
        downloaded: u64,
        total: Option<u64>,
        speed_bps: Option<u64>,
        cx: &mut Context<Self>,
    ) {
        if let Some(dl) = self.video.downloads.get_mut(&(id.clone(), video_id.clone())) {
            dl.phase = phase;
            dl.downloaded = downloaded;
            dl.total = total.or(dl.total);
            if speed_bps.is_some() || phase != "download" {
                dl.speed_bps = speed_bps;
            }
        }
        self.video.orb.update_progress(
            &id,
            &video_id,
            phase,
            downloaded,
            total,
            speed_bps,
            Instant::now(),
        );
        cx.notify();
    }

    /// 消费后台视频下载结束消息（更新列表、当前阅读器、小球与跨页轻提示）。
    pub(crate) fn handle_video_download_done(
        &mut self,
        id: ItemId,
        video_id: String,
        result: std::result::Result<fullfold_core::video::VideoDownloadSummary, String>,
        cx: &mut Context<Self>,
    ) {
        let key = (id.clone(), video_id.clone());
        let auto_play = self
            .video
            .downloads
            .remove(&key)
            .is_some_and(|dl| dl.auto_play);
        let now = Instant::now();
        match result {
            Ok(summary) => {
                let actual_vid = summary.video_id.clone();
                self.video.failures.remove(&key);
                self.video.failures.remove(&(id.clone(), actual_vid.clone()));
                let cover_ready = summary.path.with_file_name("cover.jpg").is_file();
                if cover_ready {
                    self.library.thumbs.evict_item(&id);
                }
                if let Some(slot) = Rc::make_mut(&mut self.collection.items)
                    .iter_mut()
                    .find(|item| item.id == id)
                {
                    slot.video_ready = true;
                    if cover_ready {
                        slot.has_cover = true;
                    }
                    if slot.kind == ItemKind::Video {
                        slot.bytes = summary.bytes;
                    }
                    if summary.duration_ms > 0 {
                        slot.duration_ms = summary.duration_ms;
                    }
                    if summary.width > 0 && slot.kind == ItemKind::Video {
                        slot.width = summary.width;
                    }
                    if summary.height > 0 && slot.kind == ItemKind::Video {
                        slot.height = summary.height;
                    }
                }
                if let Some(clip) = self.clip_reader.as_mut()
                    && Self::clip_matches_loaded_item(clip, &id)
                {
                    if clip.dir.is_none() {
                        clip.dir = crate::ui::reader_video::item_dir_from_file(&summary.path);
                    }
                    let rel_file = clip
                        .dir
                        .as_deref()
                        .and_then(|dir| summary.path.strip_prefix(dir).ok())
                        .map(|p| p.to_string_lossy().replace('\\', "/"))
                        .unwrap_or_else(|| {
                            if actual_vid == "v0" {
                                "files/original.mp4".to_string()
                            } else {
                                format!("files/videos/{actual_vid}.mp4")
                            }
                        });
                    clip.video = Some(bg::ReaderVideoState {
                        ready: true,
                        file: Some(summary.path.clone()),
                    });
                    if let Some(item) = clip.item.as_mut() {
                        if let Some(v) = item.videos.iter_mut().find(|v| v.id == actual_vid) {
                            v.file = Some(rel_file);
                            v.bytes = summary.bytes;
                            if summary.duration_ms > 0 {
                                v.duration_ms = summary.duration_ms;
                            }
                            if summary.width > 0 {
                                v.width = summary.width;
                            }
                            if summary.height > 0 {
                                v.height = summary.height;
                            }
                            if v.poster.is_none()
                                && let Some(dir) = clip.dir.as_deref()
                            {
                                let poster_rel = format!("files/videos/{actual_vid}.jpg");
                                if dir.join(&poster_rel).is_file() {
                                    v.poster = Some(poster_rel);
                                }
                            }
                        } else {
                            item.video_file = Some(rel_file);
                            if cover_ready && item.cover.is_none() {
                                item.cover = Some("files/cover.jpg".to_string());
                            }
                            if item.kind == ItemKind::Video {
                                item.bytes = summary.bytes;
                            }
                            if summary.duration_ms > 0 {
                                item.duration_ms = summary.duration_ms;
                            }
                            if summary.width > 0 && item.kind == ItemKind::Video {
                                item.width = summary.width;
                            }
                            if summary.height > 0 && item.kind == ItemKind::Video {
                                item.height = summary.height;
                            }
                        }
                    }
                }
                if cover_ready
                    && let Some((sel_id, item, _)) = self.collection.sel_item.as_mut()
                    && *sel_id == id
                    && item.cover.is_none()
                {
                    item.cover = Some("files/cover.jpg".to_string());
                }
                let still_on_clean_item = self.space == AppSpace::Clips
                    && !self.presentation.card_exit.is_active(&id)
                    && self.clip_reader.as_ref().is_some_and(|clip| {
                        Self::clip_matches_loaded_item(clip, &id)
                            && clip.view_mode == ui::reader_pane::ReaderViewMode::Clean
                            && clip.item.as_ref().is_some_and(|i| i.deleted_at.is_none())
                    })
                    && self.can_auto_play_inline_video();
                self.video.orb.mark_done(
                    &id,
                    &video_id,
                    &actual_vid,
                    summary.bytes,
                    !still_on_clean_item,
                    now,
                );
                if auto_play
                    && still_on_clean_item
                    && crate::snapshot_webview::video_webview_supported()
                {
                    self.activate_inline_video(id.clone(), actual_vid, cx);
                } else {
                    self.notify_reader_text_view(cx);
                }
                if still_on_clean_item {
                    self.show_notice(if summary.already_ready {
                        crate::i18n::t("视频已可离线播放").to_string()
                    } else {
                        crate::i18n::tf(
                            "视频下载完成：{}",
                            &[("0", video_intake::bytes_label(summary.bytes))],
                        )
                    });
                }
                self.refresh_stats();
                self.request_query(false);
                cx.notify();
            }
            Err(message) => {
                if message.contains(crate::i18n::t("已取消")) {
                    self.video.orb.remove_slot(&id, &video_id, now);
                    self.show_notice(crate::i18n::t("已取消视频下载").into());
                } else {
                    self.video.failures.insert(key, message.clone());
                    self.video
                        .orb
                        .mark_failed(&id, &video_id, message.clone(), now);
                    self.show_notice(crate::i18n::tf(
                        "视频下载失败：{message}",
                        &[("message", message)],
                    ));
                }
                cx.notify();
            }
        }
    }

    /// 消费「删除本地视频仅保留封面」后台回包，平滑退回未下载轻态。
    pub(crate) fn handle_video_file_deleted(
        &mut self,
        id: ItemId,
        video_id: Option<String>,
        result: std::result::Result<u64, String>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(freed) => {
                let mut any_left_in_clip = false;
                let mut clip_remaining_bytes: Option<u64> = None;
                if let Some(clip) = self.clip_reader.as_mut()
                    && Self::clip_matches_loaded_item(clip, &id)
                {
                    if let Some(item) = clip.item.as_mut() {
                        if !item.videos.is_empty() {
                            let target = video_id.as_deref().filter(|s| !s.is_empty());
                            let slot_ix = match target {
                                Some(tid) => item.videos.iter().position(|v| v.id == tid),
                                None => item
                                    .videos
                                    .iter()
                                    .position(|v| {
                                        v.file
                                            .as_deref()
                                            .is_some_and(|f| !f.trim().is_empty())
                                    })
                                    .or(Some(0)),
                            };
                            if let Some(v) = slot_ix.and_then(|ix| item.videos.get_mut(ix)) {
                                v.file = None;
                                v.bytes = 0;
                            }
                            any_left_in_clip = item
                                .videos
                                .iter()
                                .any(|v| v.file.as_deref().is_some_and(|f| !f.trim().is_empty()));
                            if !any_left_in_clip {
                                item.video_file = None;
                            }
                            if item.kind == ItemKind::Video {
                                let remaining: u64 = item.videos.iter().map(|v| v.bytes).sum();
                                item.bytes = remaining;
                                if !any_left_in_clip {
                                    item.sha256.clear();
                                }
                                clip_remaining_bytes = Some(remaining);
                            }
                        } else {
                            item.video_file = None;
                            if item.kind == ItemKind::Video {
                                item.bytes = 0;
                                item.sha256.clear();
                                clip_remaining_bytes = Some(0);
                            }
                        }
                    }
                    if !any_left_in_clip {
                        clip.video = Some(bg::ReaderVideoState {
                            ready: false,
                            file: None,
                        });
                    }
                }
                if let Some(slot) = Rc::make_mut(&mut self.collection.items)
                    .iter_mut()
                    .find(|item| item.id == id)
                {
                    if !any_left_in_clip {
                        slot.video_ready = false;
                    }
                    if slot.kind == ItemKind::Video {
                        slot.bytes = clip_remaining_bytes
                            .unwrap_or_else(|| slot.bytes.saturating_sub(freed));
                    }
                }
                if let Some((sel_id, item, _)) = self.collection.sel_item.as_mut()
                    && *sel_id == id
                    && item.kind == ItemKind::Video
                {
                    item.bytes = clip_remaining_bytes
                        .unwrap_or_else(|| item.bytes.saturating_sub(freed));
                }
                self.notify_reader_text_view(cx);
                let msg = if freed > 0 {
                    crate::i18n::tf(
                        "已删除本地视频（释放 {}），已保留封面",
                        &[("0", video_intake::bytes_label(freed))],
                    )
                } else {
                    crate::i18n::t("已清理本地视频，已保留封面").to_string()
                };
                self.show_notice(msg);
                self.refresh_stats();
                self.request_query(false);
                cx.notify();
            }
            Err(err) => {
                self.show_notice(crate::i18n::tf(
                    "清理本地视频失败：{err}",
                    &[("err", err)],
                ));
                cx.notify();
            }
        }
    }
}
