//! Main-window video download & local-file cleanup background message handlers.

use crate::*;

impl AppView {
    /// 取条目标题作为任务卡/中断确认的展示名。
    pub(crate) fn video_item_title(&self, id: &ItemId) -> String {
        self.clip_reader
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
            .unwrap_or_else(|| crate::i18n::t("视频").to_string())
    }

    /// 新下载开始时同步登记任务并展开右上 318px 任务卡。
    pub(crate) fn register_orb_download(
        &mut self,
        id: &ItemId,
        key_video_id: &str,
        is_first_video: bool,
        expected: Option<u64>,
    ) {
        // 新一轮下载开始后，之前关窗时的一次性放行不得再绕过下载退出保护。
        self.video.note_download_started();
        let title = self.video_item_title(id);
        self.video.orb.start_task(
            id.clone(),
            key_video_id.to_string(),
            title,
            is_first_video,
            expected,
            Instant::now(),
        );
        self.video.orb.show_card();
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
        self.refresh_video_ui(cx);
    }

    /// 消费后台视频下载结束消息（更新列表、当前阅读器、小球与跨页轻提示）。
    pub(crate) fn handle_video_download_done(
        &mut self,
        id: ItemId,
        video_id: String,
        result: std::result::Result<fullfold_core::video::VideoDownloadSummary, String>,
        cancelled: bool,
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
                let item_dir = crate::ui::reader_video::item_dir_from_file(&summary.path);
                let poster_rel = crate::ui::video::poster::downloaded_video_poster_rel(
                    item_dir.as_deref(),
                    &actual_vid,
                    summary.poster.as_deref(),
                );
                let cover_rel = crate::ui::video::poster::downloaded_cover_rel(
                    item_dir.as_deref(),
                    &actual_vid,
                    summary.poster.as_deref(),
                    summary.cover.as_deref(),
                );
                let cover_ready = cover_rel.is_some();
                if cover_ready {
                    self.evict_item_thumbnails(&id, cx);
                    // 立即预取列表同源缩略图：阅读器动图封面回退静态首帧也复用该缓存。
                    let _ = self.thumb_for(&id, 512);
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
                    let single_video = clip
                        .item
                        .as_ref()
                        .is_some_and(|item| item.effective_videos().len() <= 1);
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
                            if let Some(rel) = &poster_rel {
                                v.poster = Some(rel.clone());
                            } else if single_video
                                && v.poster.is_none()
                                && let Some(rel) = &cover_rel
                            {
                                v.poster = Some(rel.clone());
                            }
                        } else {
                            item.video_file = Some(rel_file);
                            if item.kind == ItemKind::Video {
                                item.bytes = summary.bytes;
                            }
                            if summary.duration_ms > 0 {
                                item.duration_ms = summary.duration_ms;
                            }
                        }
                        if item.cover.is_none()
                            && let Some(rel) = &cover_rel
                        {
                            item.cover = Some(rel.clone());
                        }
                        if item.kind == ItemKind::Video {
                            if summary.width > 0 {
                                item.width = summary.width;
                            }
                            if summary.height > 0 {
                                item.height = summary.height;
                            }
                        }
                    }
                }
                if let Some((sel_id, item, _)) = self.collection.sel_item.as_mut()
                    && *sel_id == id
                {
                    if item.cover.is_none()
                        && let Some(rel) = &cover_rel
                    {
                        item.cover = Some(rel.clone());
                    }
                    if let Some(v) = item.videos.iter_mut().find(|v| v.id == actual_vid) {
                        if let Some(rel) = &poster_rel {
                            v.poster = Some(rel.clone());
                        }
                        if summary.width > 0 {
                            v.width = summary.width;
                        }
                        if summary.height > 0 {
                            v.height = summary.height;
                        }
                    }
                    if item.kind == ItemKind::Video {
                        if summary.width > 0 {
                            item.width = summary.width;
                        }
                        if summary.height > 0 {
                            item.height = summary.height;
                        }
                    }
                }
                let still_on_clean_item = self.space == AppSpace::Clips
                    && !self.presentation.card_exit.is_active(&id)
                    && self.clip_reader.as_ref().is_some_and(|clip| {
                        Self::clip_matches_loaded_item(clip, &id)
                            && clip.view_mode == ui::reader_pane::ReaderViewMode::Clean
                            && clip.item.as_ref().is_some_and(|i| i.deleted_at.is_none())
                    })
                    && self.can_auto_play_inline_video();
                self.video.stopped.remove(&(id.clone(), video_id.clone()));
                self.video.stopped.remove(&(id.clone(), actual_vid.clone()));
                self.video.mark_completed(&id, &video_id);
                self.video.mark_completed(&id, &actual_vid);
                self.video.orb.mark_done(
                    &id,
                    &video_id,
                    &actual_vid,
                    summary.bytes,
                    !still_on_clean_item,
                    now,
                );
                if still_on_clean_item {
                    // 当前文章内完成：展开「下载完成」任务卡 + 原位状态行，替代居中 Toast。
                    self.video.orb.show_card();
                }
                if auto_play
                    && still_on_clean_item
                    && self.video.lightbox.is_none()
                    && crate::snapshot_webview::video_webview_supported()
                {
                    self.activate_inline_video(id.clone(), actual_vid, cx);
                } else {
                    self.notify_reader_text_view(cx);
                }
                // 成品宽高/封面变化后立即触发下一帧重排（不依赖 Query diff 基线）。
                self.collection.layout_sig = (255, 0, 0, 0, false);
                self.refresh_stats();
                self.request_query(false);
                cloud_note_local_change!(self, cx);
                cx.notify();
            }
            Err(message) => {
                if cancelled {
                    // 主动中断：保留「已中断，文章和封面已保留」原位状态 + 重试入口。
                    self.video.mark_stopped(&id, &video_id);
                    self.video.orb.remove_slot(&id, &video_id, now);
                    self.show_notice(crate::i18n::t("已取消视频下载").into());
                } else {
                    let kind = crate::ui::video::labels::classify_failure(&message);
                    self.video.failures.insert(key, message.clone());
                    self.video
                        .orb
                        .mark_failed(&id, &video_id, message.clone(), now);
                    let clip_open = self.clip_reader.as_ref().is_some_and(|c| {
                        c.item.as_ref().is_some_and(|i| i.id == id)
                    });
                    if clip_open {
                        self.video.orb.show_card();
                    }
                    self.show_notice(crate::ui::video::labels::failure_notice(
                        &kind, &message,
                    ));
                }
                self.refresh_video_ui(cx);
            }
        }
    }

    /// 消费「删除本地视频仅保留封面」后台回包，平滑退回未下载轻态。
    pub(crate) fn handle_video_file_deleted(
        &mut self,
        id: ItemId,
        video_id: Option<String>,
        result: std::result::Result<fullfold_core::video::DeletedVideoFile, String>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(deleted) => {
                let freed = deleted.freed_bytes;
                let deleted_slot_id = deleted.video_id.trim().to_string();
                let first_video_id = deleted.first_video_id.trim().to_string();
                let requested_vid = video_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|vid| !vid.is_empty());
                let deleted_slot = (!deleted_slot_id.is_empty())
                    .then_some(deleted_slot_id.as_str());
                let mut any_left_in_clip = false;
                let mut clip_remaining_bytes: Option<u64> = None;
                if let Some(clip) = self.clip_reader.as_mut()
                    && Self::clip_matches_loaded_item(clip, &id)
                {
                    if let Some(item) = clip.item.as_mut() {
                        if !item.videos.is_empty() {
                            let target = deleted_slot.or(requested_vid);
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
                                // 内容身份（item.sha256 / videos[].content_sha256 / content_bytes）释放时永不清空。
                                clip_remaining_bytes = Some(remaining);
                            }
                        } else {
                            item.video_file = None;
                            if item.kind == ItemKind::Video {
                                item.bytes = 0;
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
                if !deleted_slot_id.is_empty() {
                    let first = (!first_video_id.is_empty()).then_some(first_video_id.as_str());
                    self.video
                        .clear_deleted_done_slot(&id, &deleted_slot_id, first);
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
                cloud_note_local_change!(self, cx);
                cx.notify();
            }
            Err(err) => {
                self.show_notice(crate::i18n::tf(
                    "清理本地视频失败：{err}",
                    &[("err", err)],
                ));
                self.refresh_video_ui(cx);
            }
        }
    }

    /// 网页剪藏落库后：若开启「剪藏时自动离线下载」，按未就绪槽位触发下载。
    /// 已有待下载（如引擎缺失）时不重复弹提示，也不覆盖既有待下载槽位。
    pub(crate) fn auto_download_captured_videos(
        &mut self,
        saved: Vec<(ItemId, Vec<String>)>,
        cx: &mut Context<Self>,
    ) {
        let plan = crate::state::video_capture::capture_saved_auto_download_plan(
            self.settings.video_auto_download_on_clip,
            &saved,
        );
        for (item_id, video_id) in plan {
            if self.video.pending_download.is_some() {
                break;
            }
            self.start_video_download_at(item_id, Some(video_id), false, false, cx);
        }
    }

    /// 拖拽松手提交的视频：仅在用户明确松手后立即尝试下载一次。
    /// 已下载不重下；引擎缺失只提示，不自动安装，也不留待联网/装好后自动续下。
    pub(crate) fn auto_download_intake_video(&mut self, id: ItemId, cx: &mut Context<Self>) {
        #[cfg(not(target_family = "wasm"))]
        let ready = self
            .bg
            .shared_backend
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
            .and_then(|backend| backend.video_state(&id).ok())
            .map(|state| state.ready)
            .unwrap_or(false);
        #[cfg(target_family = "wasm")]
        let ready = false;
        if ready {
            self.show_notice(crate::i18n::t("视频已下载，无需重复下载").to_string());
            return;
        }
        #[cfg(not(target_family = "wasm"))]
        if crate::video_extras::resolved_toolset().is_err() {
            self.show_notice(
                crate::i18n::t("已保存视频条目；视频下载引擎未安装，未开始下载").to_string(),
            );
            return;
        }
        self.start_video_download_at(id, None, false, false, cx);
    }

    /// 视频秒存（粘贴链接 / 桥存视频 / 拖拽松手）完成：通知、刷新；仅拖拽松手请求时立即下载一次。
    pub(crate) fn handle_video_intake_done(
        &mut self,
        result: std::result::Result<bg::VideoIntakeNotice, String>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(notice) => {
                if !notice.duplicate {
                    crate::telemetry::increment("clip_save");
                    cloud_note_local_change!(self, cx);
                }
                let auto_download =
                    notice.auto_download || self.settings.video_auto_download_on_clip;
                let intake_id = notice.id.clone();
                let suffix = notice
                    .expected_bytes
                    .map(|bytes| {
                        crate::i18n::tf(
                            "，预计 {}",
                            &[("0", format!("{}", video_intake::bytes_label(bytes)))],
                        )
                    })
                    .unwrap_or_default();
                let text = if auto_download {
                    if notice.duplicate {
                        crate::i18n::tf(
                            "视频已在库中：{}{suffix}",
                            &[("0", format!("{}", notice.title)), ("suffix", format!("{}", suffix))],
                        )
                    } else {
                        crate::i18n::tf(
                            "已保存视频并提交下载：{}{suffix}",
                            &[("0", format!("{}", notice.title)), ("suffix", format!("{}", suffix))],
                        )
                    }
                } else if notice.duplicate {
                    crate::i18n::tf(
                        "视频剪藏已在库中：{}{suffix}",
                        &[("0", format!("{}", notice.title)), ("suffix", format!("{}", suffix))],
                    )
                } else {
                    crate::i18n::tf(
                        "已秒存视频剪藏：{}{suffix}（不会自动下载）",
                        &[("0", format!("{}", notice.title)), ("suffix", format!("{}", suffix))],
                    )
                };
                self.show_notice(text);
                self.refresh_stats();
                self.request_query(false);
                if auto_download {
                    self.auto_download_intake_video(intake_id, cx);
                }
            }
            Err(message) => self.show_notice(
                crate::i18n::tf("视频秒存失败：{message}", &[("message", format!("{}", message))]),
            ),
        }
    }
}
