//! Main-window background message handling.

use crate::*;

impl AppView {
    pub(crate) fn handle_activity_message(&mut self, msg: Msg, window: &mut Window, cx: &mut Context<Self>) {
        match msg {
            Msg::QuietDone(result) => match result {
                Ok(path) => {
                    crate::telemetry::increment("export_quiet");
                    self.show_notice(crate::i18n::tf("已导出 {}", &[("0", format!("{}", path.display()))]));
                }
                Err(e) => self.notify_important(
                    "quiet-export",
                    crate::i18n::t("导出失败"),
                    e,
                    true,
                    None,
                ),
            },
            Msg::QuietLibraries(res) => {
                // 仓库选择器与导出弹窗共用同一个列库任务：按当前打开的弹窗路由。
                if self.quiet_integration.quiet_dialog.is_some() {
                    self.handle_quiet_libraries(res);
                } else {
                    self.handle_quiet_repo_picker_libraries(res);
                    cx.notify();
                }
            }
            Msg::ObsidianVaults(vaults) => {
                self.handle_obsidian_vaults(vaults.clone());
                if self.quiet_integration.quiet_dialog.is_some() {
                    self.handle_export_obsidian_vaults(vaults);
                }
                cx.notify();
            }
            Msg::QuietGalleryScanned { repo_id, result } => {
                self.apply_quiet_gallery_scan(repo_id, result, window, cx);
            }
            Msg::QuietGalleryProgress { repo_id, progress } => {
                if self.quiet.pending
                    && self.quiet.loaded_repo.as_deref() == Some(repo_id.as_str())
                    && self.quiet_gallery_active()
                {
                    self.quiet.scan_progress = Some(progress);
                    cx.notify();
                }
            }
            Msg::QuietGalleryCanceled { repo_id } => {
                if self.quiet.loaded_repo.as_deref() == Some(repo_id.as_str()) {
                    let auto = std::mem::take(&mut self.quiet.cancel_auto);
                    self.quiet.pending = false;
                    self.quiet.scan_progress = None;
                    self.quiet.scan_cancel = None;
                    // 取消不落错误态：已有结果与手动暂停保留；其余才回隐藏态。
                    self.quiet.phase.settle_after_cancel();
                    // 离开视图触发的取消：用户很可能马上回来，回到视图后自动重扫，
                    // 但手动「暂停扫描」不能自动重扫，必须停在「已暂停」。
                    if auto
                        && self.quiet_gallery_active()
                        && !matches!(
                            self.quiet.phase,
                            ui::quiet_gallery_view::QuietGalleryPhase::Paused
                        )
                    {
                        if let crate::NavSel::QuietRepo(id) = &self.navigation.nav {
                            let id = id.clone();
                            self.request_quiet_repo_scan(&id);
                        }
                    }
                    cx.notify();
                }
            }
            Msg::QuietThumb { source, px, path } => {
                self.apply_quiet_thumb(source, px, path, cx);
            }
            Msg::QuietFolders {
                library_key,
                result,
            } => self.handle_quiet_folders(library_key, result),
            Msg::QuietFolderCreated {
                library,
                library_key,
                cli_library,
                result,
            } => {
                self.handle_quiet_folder_created(library, library_key, cli_library, result, window, cx);
            }
            Msg::QuietCliDone(res) => {
                let ok = res.is_ok();
                self.handle_quiet_cli_done(res);
                // 导出成功后刷新当前阅读器条目；单向导出模式下 Share 菜单始终只显示「导出到 Quiet」。
                if ok {
                    crate::telemetry::increment("export_quiet");
                    if let Some(id) = self.clip_reader.as_ref().map(|clip| clip.id.clone()) {
                        self.bg.send(Job::Item {
                            id,
                            want_exif: false,
                        });
                    }
                }
            }
            msg @ (Msg::QuietSyncItem { .. }
            | Msg::QuietScanDone { .. }
            | Msg::QuietNotesPushed { .. }
            | Msg::QuietUnlinked { .. }
            | Msg::QuietVersions { .. }
            | Msg::QuietVersionContent { .. }
            | Msg::QuietVersionRestored { .. }
            | Msg::QuietRemoteApplied { .. }) => {
                self.handle_quiet_activity_message(msg, window, cx);
            }
            Msg::QuietDocsFound { result } => {
                self.handle_quiet_docs_found(result);
                cx.notify();
            }
            Msg::QuietDocLinked { id, result } => {
                self.handle_quiet_doc_linked(id, result);
                cx.notify();
            }
            Msg::QuietImportProgress {
                done,
                total,
                title,
            } => {
                if let Some(q) = &mut self.quiet_integration.quiet_dialog {
                    q.export_done = done;
                    q.export_total = total;
                    q.export_current = title;
                }
                cx.notify();
            }
            Msg::CaptureSaved {
                accepted,
                duplicates,
                kind,
            } => {
                if accepted > 0 {
                    crate::telemetry::increment(match kind {
                        CaptureKind::Article => "clip_save",
                        CaptureKind::Images => "image_save",
                    });
                }
                let msg = if duplicates > 0 {
                    crate::i18n::tf("已收入收件箱 {accepted} 项，重复 {duplicates} 项", &[("accepted", format!("{}", accepted)), ("duplicates", format!("{}", duplicates))])
                } else {
                    crate::i18n::tf("已收入收件箱 {accepted} 项", &[("accepted", format!("{}", accepted))])
                };
                self.show_notice(msg);
                self.refresh_stats();
                self.request_query(false);
            }
            Msg::VideoIntakeDone { result } => match result {
                Ok(notice) => {
                    if !notice.duplicate {
                        crate::telemetry::increment("clip_save");
                    }
                    let suffix = notice
                        .expected_bytes
                        .map(|bytes| crate::i18n::tf("，预计 {}", &[("0", format!("{}", video_intake::bytes_label(bytes)))]))
                        .unwrap_or_default();
                    let text = if notice.duplicate {
                        crate::i18n::tf("视频剪藏已在库中：{}{suffix}", &[("0", format!("{}", notice.title)), ("suffix", format!("{}", suffix))])
                    } else {
                        crate::i18n::tf("已秒存视频剪藏：{}{suffix}（不会自动下载）", &[("0", format!("{}", notice.title)), ("suffix", format!("{}", suffix))])
                    };
                    self.show_notice(text);
                    self.refresh_stats();
                    self.request_query(false);
                }
                Err(message) => self.show_notice(crate::i18n::tf("视频秒存失败：{message}", &[("message", format!("{}", message))])),
            },
            Msg::VideoIntakeFailed { title, reason } => {
                self.notify_important("video-intake-failed", &title, reason, true, None);
            }
            Msg::VideoEngineRequired { message } => {
                self.notify_important(
                    "video-engine-required",
                    crate::i18n::t("视频引擎未安装"),
                    message,
                    false,
                    Some(ui::notifications::NoticeAction::OpenVideoSettings),
                );
            }
            Msg::VideoDownloadProgress {
                id,
                video_id,
                phase,
                downloaded,
                total,
                speed_bps,
            } => {
                if let Some(dl) = self.video.downloads.get_mut(&(id, video_id)) {
                    dl.phase = phase;
                    dl.downloaded = downloaded;
                    // 引擎没回报总量时沿用此前的估计，避免进度条从头再来。
                    dl.total = total.or(dl.total);
                    if speed_bps.is_some() || phase != "download" {
                        dl.speed_bps = speed_bps;
                    }
                    cx.notify();
                }
            }
            Msg::VideoDownloadDone {
                id,
                video_id,
                result,
            } => {
                let key = (id.clone(), video_id.clone());
                let auto_play = self
                    .video
                    .downloads
                    .remove(&key)
                    .is_some_and(|dl| dl.auto_play);
                match result {
                    Ok(summary) => {
                        let actual_vid = summary.video_id.clone();
                        self.video.failures.remove(&key);
                        self.video.failures.remove(&(id.clone(), actual_vid.clone()));
                        // 下载后 ffmpeg 可能补抽了首帧封面：清掉该条目的缩略图缓存
                        // （含历史「无封面」负缓存），让列表与阅读器当场换上新封面。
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
                        // 正在阅读该条目：必须严格校验已加载完成且 `clip.item.id == id`，
                        // 杜绝切条目过渡期把新条目的视频元数据脏写到旧条目上。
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
                                if let Some(v) =
                                    item.videos.iter_mut().find(|v| v.id == actual_vid)
                                {
                                    v.file = Some(rel_file.clone());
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
                        // 信息栏/详情持有同一份已加载条目：封面字段同步补上。
                        if cover_ready
                            && let Some((sel_id, item, _)) = self.collection.sel_item.as_mut()
                            && *sel_id == id
                            && item.cover.is_none()
                        {
                            item.cover = Some("files/cover.jpg".to_string());
                        }
                        // 原位视频块触发的下载：仅当用户仍停留在该未删、未离场条目的无遮挡纯净阅读页时自动开播。
                        let still_on_clean_item = self.space == AppSpace::Clips
                            && !self.presentation.card_exit.is_active(&id)
                            && self.clip_reader.as_ref().is_some_and(|clip| {
                                Self::clip_matches_loaded_item(clip, &id)
                                    && clip.view_mode == ui::reader_pane::ReaderViewMode::Clean
                                    && clip.item.as_ref().is_some_and(|i| i.deleted_at.is_none())
                            })
                            && self.can_auto_play_inline_video();
                        if auto_play
                            && still_on_clean_item
                            && crate::snapshot_webview::video_webview_supported()
                        {
                            self.video.activate_video(id.clone(), actual_vid);
                            self.notify_reader_text_view(cx);
                        }
                        self.show_notice(if summary.already_ready {
                            crate::i18n::t("视频已可离线播放").to_string()
                        } else {
                            crate::i18n::tf("视频下载完成：{}", &[("0", format!("{}", video_intake::bytes_label(summary.bytes)))])
                        });
                        self.refresh_stats();
                        self.request_query(false);
                        cx.notify();
                    }
                    Err(message) => {
                        // 取消是用户主动行为：清干净状态，不落「失败」。
                        if message.contains(crate::i18n::t("已取消")) {
                            self.show_notice(crate::i18n::t("已取消视频下载").into());
                        } else {
                            self.video.failures.insert(key, message.clone());
                            self.show_notice(crate::i18n::tf("视频下载失败：{message}", &[("message", format!("{}", message))]));
                        }
                        cx.notify();
                    }
                }
            }
            Msg::VideoEnginesReport { result } => {
                self.video.engines = Some(result);
                cx.notify();
            }
            Msg::VideoEngineProgress {
                tool,
                stage,
                downloaded,
                total,
            } => {
                if let Some(ui) = &mut self.video.install
                    && ui.tool == tool
                {
                    ui.stage = stage;
                    ui.downloaded = downloaded;
                    ui.total = total;
                }
                cx.notify();
            }
            Msg::VideoEngineInstalled { tool, result } => {
                if self.video.install.as_ref().is_some_and(|ui| ui.tool == tool) {
                    self.video.install = None;
                }
                match result {
                    Ok(path) => {
                        self.video.install_error = None;
                        self.show_notice(crate::i18n::tf("{} 已安装：{}", &[("0", format!("{}", tool.label())), ("1", format!("{}", path.display()))]));
                        // 装好组件：若刚才有因缺引擎停下的下载，自动续上。
                        self.resume_pending_video_download(cx);
                    }
                    Err(message) => {
                        // 安装取消 / 失败：挂起的自动续下随本次意图一起作废，
                        // 之后任意一次安装成功都不该把旧视频重新拉起来。
                        self.video.clear_pending();
                        // 取消不算失败；其余错误持久留在卡片下方，可一键重试。
                        if message.contains(crate::i18n::t("已取消")) {
                            self.show_notice(message);
                        } else {
                            self.video.install_error = Some(crate::i18n::tf("{} 安装失败：{message}", &[("0", format!("{}", tool.label())), ("message", format!("{}", message))]));
                        }
                    }
                }
                // 安装结束立即复检一次，行状态与按钮随之更新。
                self.bg.send(Job::VideoEnginesStatus);
                cx.notify();
            }
            Msg::VideoEngineImported { tool, result } => {
                self.video.importing = false;
                match result {
                    Ok(path) => {
                        self.video.install_error = None;
                        self.show_notice(crate::i18n::tf("{} 已从本地导入：{}", &[("0", format!("{}", tool.label())), ("1", format!("{}", path.display()))]));
                        // 本地导入同样算「装好组件」：缺引擎停下的下载自动续上。
                        self.resume_pending_video_download(cx);
                    }
                    Err(message) => {
                        self.video.install_error =
                            Some(crate::i18n::tf("{} 导入失败：{message}", &[("0", format!("{}", tool.label())), ("message", format!("{}", message))]));
                    }
                }
                self.bg.send(Job::VideoEnginesStatus);
                cx.notify();
            }
            Msg::ProxyTestResult { result } => {
                self.video.proxy_testing = false;
                self.video.proxy_result = Some(result);
                cx.notify();
            }
            Msg::BridgePairRequest { request } => {
                let app_name = crate::edition::current().app_name();
                let prompt =
                    ui::notifications::pair_prompt_from_info(&request, app_name);
                let request_id = prompt.request_id.clone();
                let wait = request.expires_in + Duration::from_millis(200);
                self.pair_prompt = Some(prompt);
                #[cfg(not(target_family = "wasm"))]
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(wait).await;
                    let _ = this.update(cx, |this, cx| {
                        if this
                            .pair_prompt
                            .as_ref()
                            .is_some_and(|prompt| prompt.request_id == request_id)
                        {
                            this.pair_prompt = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
                #[cfg(target_family = "wasm")]
                let _ = (request_id, wait);
                cx.notify();
            }
            Msg::BridgeOpenItem { id } => {
                if let Some(ix) = self.collection.items.iter().position(|item| item.id == id) {
                    self.collection.selection = vec![id.clone()];
                    self.collection.anchor_ix = Some(ix);
                    self.load_selection();
                    self.open_any(ix, window, cx);
                    self.show_notice(crate::i18n::t("已在 Fullfold 中打开").into());
                } else {
                    // 当前筛选看不到该条目：回到全部视图并刷新，用户能在收件箱里找到它。
                    self.navigation.nav = NavSel::All;
                    self.navigation.search_text.clear();
                    self.request_query(true);
                    self.show_notice(crate::i18n::t("已定位到条目所在视图，请在收件箱中查看").into());
                }
                cx.notify();
            }
            Msg::Items(items) => {
                self.collection.sel_items = items;
            }
            Msg::Patched {
                id,
                prev_highlights,
                result,
            } => match result {
                Ok(item) => {
                    // 同步更新单选详情、多选列表与画廊卡片（确保标题立即同步）
                    if matches!(&self.collection.sel_item, Some((cur, _, _)) if cur == &id) {
                        let exif = self.collection.sel_item.as_ref().and_then(|(_, _, e)| e.clone());
                        self.collection.sel_item = Some((id.clone(), item.clone(), exif));
                    }
                    if let Some(slot) = self.collection.sel_items.iter_mut().find(|i| i.id == id) {
                        *slot = item.clone();
                    }
                    if let Some(slot) = Rc::make_mut(&mut self.collection.items)
                        .iter_mut()
                        .find(|i| i.id == id)
                    {
                        slot.title = item.title.clone();
                        slot.favorite = item.favorite;
                        slot.read = item.read;
                        slot.highlight_count = item.highlights.len();
                        slot.tags = item.tags.clone();
                    }
                    let mut sync_hl = false;
                    if let Some(clip) = &mut self.clip_reader {
                        // 以「正在展示的条目」为准，而不是目标 id：切条目期间
                        // clip.item 仍是上一篇，补丁回包不能提前把它换成新条目。
                        if clip.item.as_ref().is_some_and(|i| i.id == id) {
                            let prev_hl = clip
                                .item
                                .as_ref()
                                .map(|i| i.highlights.clone())
                                .unwrap_or_default();
                            sync_hl = prev_hl != item.highlights;
                            let mut next = item.clone();
                            // 阅读器会把正文里的远程图片补记进 failed_images；
                            // 回包只带核心层数据，这里重新补一次，避免提示条闪没。
                            // 用户已点 × 关闭过提示的条目不再补记。
                            if !next.failed_images_dismissed {
                                if let Some(md) = clip.markdown.as_deref() {
                                    ui::reader_pane::record_remote_images(&mut next.failed_images, md);
                                }
                            }
                            clip.item = Some(next);
                        }
                    }
                    if sync_hl {
                        self.sync_clip_highlights(cx);
                    }
                    // 新增 / 修改 / 删除的批注实时推到 Quiet（异步，失败进待推队列）。
                    self.maybe_queue_quiet_notes(&item, &prev_highlights, cx);
                    self.refresh_stats();
                    if self.edit_may_change_view() {
                        self.defer_query_after_exit();
                    }
                }
                Err(e) => self.notify_important(
                    "patch-failed",
                    crate::i18n::t("修改未保存"),
                    e,
                    true,
                    None,
                ),
            },
            Msg::OpDone { what, result } => match result {
                Ok(()) => {
                    self.refresh_stats();
                    match what {
                        "trash" => {
                            self.defer_query_after_exit();
                        }
                        "restore" | "purge" | "empty_trash" => {
                            self.request_query(true);
                        }
                        "patch_many" => {
                            self.load_selection();
                            self.defer_query_after_exit();
                        }
                        "delete_folder" => {
                            if let Some(del_id) = self.pending_deleted_folder.take() {
                                if self.navigation.nav == NavSel::Folder(del_id.clone()) {
                                    self.navigation.nav = NavSel::All;
                                    self.collection.reset_scroll_pending = true;
                                }
                                // 文件夹芯片随文件夹删除一并移除，避免指向已不存在的条件。
                                self.navigation.conds.folders.retain(|f| f != &del_id);
                            }
                            self.load_selection();
                            self.request_query(false);
                        }
                        "create_folder"
                        | "rename_folder"
                        | "move_folder"
                        | "create_tag"
                        | "delete_tag" => {
                            self.load_selection();
                            self.request_query(false);
                        }
                        _ => {
                            if self.edit_may_change_view() {
                                self.request_query(false);
                            }
                        }
                    }
                }
                Err(e) => {
                    self.pending_deleted_folder = None;
                    // 改色失败：本地乐观值还没落盘，重拉盘上状态让侧栏回滚。
                    if let Some(job) = folder_resync_job_after_failure(what, self.space.scope()) {
                        self.bg.send(job);
                    }
                    self.notify_important(
                        "op-failed",
                        crate::i18n::t("操作未完成"),
                        e,
                        true,
                        None,
                    );
                }
            },
            Msg::ImportProgress(p) => {
                let now = Instant::now();
                let mut show_card = false;
                if let Some(im) = &mut self.interaction.import {
                    im.done = p.done;
                    im.total = p.total;
                    if p.total > 0 {
                        im.target = (p.done as f32 / p.total as f32).clamp(0.0, 1.0);
                    } else {
                        im.target = (im.target + 0.07).min(0.9);
                    }
                    show_card = import_card_due(p.total, im.started_at, now);
                }
                // 文件数 ≥3 或耗时超 600ms：弹出可取消的进度卡（「已完成 X/Y · 取消」）。
                if show_card && !self.interaction.import.as_ref().is_some_and(|im| im.cancelling) {
                    let detail = if p.total > 0 {
                        crate::i18n::tf("已完成 {} / {}（重复 {}，失败 {}）", &[("0", format!("{}", p.done)), ("1", format!("{}", p.total)), ("2", format!("{}", p.duplicates)), ("3", format!("{}", p.failed))])
                    } else {
                        crate::i18n::tf("已处理 {} 项", &[("0", format!("{}", p.done))])
                    };
                    self.notices.push_card(
                        "import-progress",
                        crate::i18n::t("正在导入素材"),
                        detail,
                        ui::notifications::Tone::Neutral,
                        Some(ui::notifications::NoticeAction::CancelImport),
                        now,
                    );
                }
            }
            Msg::ImportDone(result) => {
                let cancelled = self
                    .interaction
                    .import
                    .as_ref()
                    .map(|im| im.cancelling)
                    .unwrap_or(false);
                self.interaction.import = None;
                self.notices.remove_card("import-progress");
                match result {
                    Ok(report) if cancelled => {
                        if report.imported > 0 {
                            crate::telemetry::increment("image_save");
                        }
                        self.show_notice(crate::i18n::tf("已取消导入，保存了已完成的 {} 项", &[("0", format!("{}", report.imported))]));
                    }
                    Ok(report) => {
                        if report.imported > 0 {
                            crate::telemetry::increment("image_save");
                        }
                        for (name, reason) in &report.failed {
                            eprintln!("IMPORT failed {name}: {reason}");
                        }
                        let mut msg = if std::mem::take(&mut self.interaction.capture_import_pending) {
                            if report.failed.is_empty() {
                                crate::i18n::tf("已收入收件箱 {} 项，重复 {} 项", &[("0", format!("{}", report.imported)), ("1", format!("{}", report.duplicates))])
                            } else {
                                crate::i18n::tf("已收入收件箱 {} 项，重复 {} 项，失败 {} 项", &[("0", format!("{}", report.imported)), ("1", format!("{}", report.duplicates)), ("2", format!("{}", report.failed.len()))])
                            }
                        } else if report.duplicates == 0 && report.failed.is_empty() {
                            crate::i18n::tf("已导入 {} 张素材", &[("0", format!("{}", report.imported))])
                        } else {
                            crate::i18n::tf("导入完成：新增 {}，重复 {}，失败 {}", &[("0", format!("{}", report.imported)), ("1", format!("{}", report.duplicates)), ("2", format!("{}", report.failed.len()))])
                        };
                        if let Some((name, reason)) = report.failed.first() {
                            msg.push_str(&format!("（{name}：{reason}）"));
                        }
                        self.show_notice(msg);
                        if !report.failed.is_empty() {
                            let sample = report
                                .failed
                                .iter()
                                .take(2)
                                .map(|f| f.0.clone())
                                .collect::<Vec<_>>()
                                .join("、");
                            self.notify_important(
                                "import-failed",
                                crate::i18n::tf("导入未全部完成（失败 {} 项）", &[("0", format!("{}", report.failed.len()))]),
                                crate::i18n::tf("{sample}{}。可重试扫描或检查磁盘写入权限。", &[("sample", format!("{}", sample)), ("0", format!("{}", if report.failed.len() > 2 { crate::i18n::t(" 等") } else { "" }))]),
                                true,
                                Some(ui::notifications::NoticeAction::RetryRescan),
                            );
                        }
                        self.refresh_stats();
                        self.request_query(false);
                    }
                    Err(e) => {
                        self.notify_important(
                            "import-failed",
                            crate::i18n::t("导入失败"),
                            e,
                            true,
                            Some(ui::notifications::NoticeAction::RetryRescan),
                        );
                    }
                }
            }
            Msg::CacheUsage(result) => {
                self.cache_pending = false;
                if let Ok(usage) = result {
                    self.cache_usage = Some(usage);
                }
                cx.notify();
            }
            Msg::CacheCleared(result) => {
                self.cache_pending = false;
                match result {
                    Ok(freed) => {
                        self.show_notice(crate::i18n::tf("已清理缩略图缓存，释放 {}", &[("0", format!("{}", video_intake::bytes_label(freed)))]));
                        self.request_cache_usage(cx);
                        // 列表缩略图会按需重建：请求一次刷新让当前视图自然回填。
                        self.request_query(false);
                    }
                    Err(e) => self.notify_failure(crate::i18n::t("清理缓存失败"), e),
                }
                cx.notify();
            }
            Msg::Thumb { id, px, path } => {
                match path {
                    Ok(p) => self.library.thumbs.insert(id, px, p),
                    Err(_) => self.library.thumbs.mark_failed(&id, px),
                }
                // 动图首帧/大图缩略图到达后要立刻重绘，否则 Detail 会停在加载提示。
                cx.notify();
            }
            Msg::OriginalPath { id, path } => {
                self.library.orig_pending.remove(&id);
                if let Ok(p) = path {
                    self.library.orig_failed.remove(&id);
                    self.library.orig_cache.insert(id.clone(), p.clone());
                    // 原图路径回填后立刻重绘，让预览从「正在加载原图」切到 Ready。
                    cx.notify();
                } else if let Err(reason) = path {
                    // 记下失败，渲染层据此显示「原图丢失」兜底卡，且不再重发请求。
                    self.library.orig_failed.insert(id, reason);
                    cx.notify();
                }
            }
            Msg::CopyReady {
                paths,
                image_bytes,
                error,
            } => {
                if let Some(err) = error {
                    self.show_notice(err);
                } else if let Some((bytes, ext)) = image_bytes {
                    let fmt = match ext.as_str() {
                        "jpg" | "jpeg" => ImageFormat::Jpeg,
                        "gif" => ImageFormat::Gif,
                        "webp" => ImageFormat::Webp,
                        "bmp" => ImageFormat::Bmp,
                        "tif" | "tiff" => ImageFormat::Tiff,
                        "ico" => ImageFormat::Ico,
                        _ => ImageFormat::Png,
                    };
                    let img = Image::from_bytes(fmt, bytes);
                    cx.write_to_clipboard(ClipboardItem::new_image(&img));
                    self.show_notice(crate::i18n::t("已复制原图到剪贴板").into());
                } else if !paths.is_empty() {
                    let joined = paths
                        .iter()
                        .map(|p| p.display().to_string())
                        .collect::<Vec<_>>()
                        .join("\n");
                    cx.write_to_clipboard(ClipboardItem::new_string(joined));
                    self.show_notice(crate::i18n::tf("已复制 {} 个文件路径到剪贴板", &[("0", format!("{}", paths.len()))]));
                }
            }
            Msg::Notice(msg) => self.show_notice(msg),
            Msg::Rescanned(result) => {
                match result {
                    Ok(()) => self.show_notice(crate::i18n::t("储存库扫描完成").into()),
                    Err(e) => self.notify_failure(crate::i18n::t("扫描储存库失败"), e),
                }
                self.request_query(false);
                self.refresh_stats();
                // 扫描会重建索引并清空正文副表：同会话内立即补一次后台回填。
                #[cfg(not(target_family = "wasm"))]
                if !self.fake_backend {
                    self.bg.send(Job::BodyBackfill);
                }
            }
            Msg::BodyBackfillDone { indexed, ms } => {
                crate::logging::line(
                    "info",
                    &format!("body-backfill done indexed={indexed} elapsed={ms}ms"),
                );
            }
            _ => unreachable!("message dispatched to wrong handler"),
        }
    }
}
