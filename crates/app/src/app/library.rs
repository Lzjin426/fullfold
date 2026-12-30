//! Main-window coordination.

use crate::*;

impl AppView {
    /// 全库扫描回包：提示结果、刷新查询与统计，活跃剪藏配图目录同步重取并续跑正文回填。
    pub(crate) fn handle_rescanned(
        &mut self,
        result: std::result::Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        let succeeded = result.is_ok();
        match result {
            Ok(()) => self.show_notice(crate::i18n::t("储存库扫描完成").into()),
            Err(e) => self.notify_failure(crate::i18n::t("扫描储存库失败"), e),
        }
        self.request_query(false);
        self.refresh_stats();
        if succeeded {
            self.refresh_clip_images_if_active(cx);
        }
        // 扫描会重建索引并清空正文副表：同会话内立即补一次后台回填。
        #[cfg(not(target_family = "wasm"))]
        if !self.fake_backend {
            self.bg.send(Job::BodyBackfill);
            self.bg.send(Job::PaletteBackfill);
        }
    }

    pub(crate) fn attach_library(&mut self, info: LibraryInfo, window: &mut Window, cx: &mut Context<Self>) {
        // 换库前先把未提交的标题 / 备注写回旧库条目，并暂存阅读器批注草稿（按库路径隔离保留，不落盘）。
        self.flush_editing(cx);
        self.stash_active_annotation_draft(cx);
        // 切库：旧库的删标清理资格/重试卡立即作废，旧回包与旧任务不得影响新库。
        self.invalidate_tag_cleanups_for_library_switch();
        self.quiet.apple.clear_imported();
        // 换库：旧库打开的独立对照窗立即关闭，避免悬挂旧库图片路径或迟到窗口残留。
        self.close_all_compare_windows(cx);
        self.close_all_reader_popouts(cx);
        // 全新安装 / 首次建库引导：更新卡必须保持安静，只静默记录版本号。
        // 必须在 remember() 写入 recent 之前判断，否则新装也会被当成老用户；
        // 同时要求没有上次库路径，避免「上次库失效、重新选库」的老用户被当成新装。
        let fresh_install = whats_new::is_fresh_install(
            self.settings.recent.is_empty(),
            self.settings.last.as_deref(),
        );
        let onboarding = fresh_install
            && self
                .welcome
                .as_ref()
                .map(|w| !w.can_cancel)
                .unwrap_or(false);
        let onboarding_new_lib = onboarding
            && self
                .welcome
                .as_ref()
                .is_some_and(|w| w.created_new);
        // 触发判定也要在 remember()/save 之前完成，已读版本随同一次写盘落盘。
        let perf = self.perf_on
            || self.is_fake
            || boot_perf::enabled()
            || self.showcase_scene.is_some();
        let decision = whats_new::decide(
            self.settings.last_seen_version.as_deref(),
            env!("CARGO_PKG_VERSION"),
            fresh_install,
            onboarding,
            perf,
        );
        if decision.record {
            self.settings.last_seen_version = Some(env!("CARGO_PKG_VERSION").to_string());
        }
        // 换库：旧库的离线快照立刻释放，避免继续持有旧库路径的 WebView。
        self.snapshot_webview.destroy();
        let previous_root = self.lib.as_ref().map(|lib| lib.root.clone());
        self.bg.root = Some(info.root.clone());
        self.lib = Some(info.clone());
        self.cloud_sync_reset_for_library(window, cx);
        // 切换资料库后旧库缩略图路径索引立即清理（同库重开保留，供跨会话直出）。
        #[cfg(not(target_family = "wasm"))]
        if let Some(previous) = previous_root.filter(|root| root != &info.root) {
            let thumbs_dir = crate::state::thumb_cache::thumbs_cache_dir(&previous);
            crate::state::thumb_cache::clear_thumb_hints(&thumbs_dir);
        }
        self.reset_apple_live_playback();
        let cache_root = fullfold_core::meta_dir(&info.root).join("cache");
        // 旧版预览实况导出的伴生视频缓存已废弃，打开图库时顺手清掉。
        #[cfg(not(target_family = "wasm"))]
        let _ = fullfold_core::cache::remove_legacy_apple_live_cache(&cache_root);
        self.quiet.thumbs.set_cache_root(cache_root);
        self.library.reset_for_library(window, cx);
        self.storage_usage = None;
        self.storage_pending = false;
        self.storage = state::storage::StorageUiState::default();
        #[cfg(not(target_family = "wasm"))]
        {
            crash_report::set_library_path(Some(info.root.clone()));
            crash_report::set_library_title(Some(info.name.clone()));
        }
        self.collection.reset_for_library();
        self.modal.reset_for_library();
        self.settle_exit_for_library_switch(cx);
        self.media_notes.reset_for_library();
        self.translation.reset_for_library();
        self.notices.dismiss_undo_toast();
        self.clear_quicklook_backdrop();
        self.collection.hovered_gallery_item = None;
        self.collection.space_hold_opened_at = None;
        self.reader = None;
        self.clip_reader = None;
        // 换库：旧库配图状态/在飞请求与待定位目标全部作废。
        self.image_adopt_flow.library_generation =
            self.image_adopt_flow.library_generation.wrapping_add(1);
        self.image_adopt_flow.pending_gallery_locate = None;
        self.image_adopt_flow.snapshot_menu = None;
        self.rating_flow
            .reset_for_library(self.image_adopt_flow.library_generation);
        self.clip_images.reset_for_library();
        if let Some(input) = &self.clip_images.search {
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.quiet_integration.reset_for_library();
        self.migration.invalidate_library(self.library.library_generation);
        self.video.reset_for_library();
        self.window_controls.reset_for_library();
        self.article_meta.clear();
        self.article_meta_pending.clear();
        self.presentation.reset_for_library();
        self.modal.dialog = None;
        self.interaction.reset_for_library();
        self.reset_clipboard_prompt_for_library();
        self.navigation.context_menu = None;
        self.undo_stack.clear();
        self.presentation.loading.reset();
        self.break_view_motion();
        self.presentation.load_error = None;
        self.navigation.collapsed_folders.clear();
        self.clip_focus_mode = false;
        self.chrome.reset_for_library(self.space);
        self.navigation.reset_for_library(self.showcase_scene.is_none() && !boot_perf::enabled());
        self.clear_tag_batch_failure_cards();
        let search = self.navigation.search.clone();
        search.update(cx, |state, cx| state.set_value("", window, cx));
        self.navigation.conds.clear();
        self.navigation.hist.clear();
        self.navigation.hist_ix = 0;
        self.hist_push();
        self.collection.layout_sig = (255, 0, 0, 0, false);
        self.collection.reset_scroll_pending = true;
        self.presentation.roll_total = RollingNumber::new(0);
        if !self.is_fake {
            self.settings.remember(&info.root.display().to_string());
            self.save_preferences();
        }
        self.updates.reset_for_library(decision.show && whats_new::current_release().is_some());
        // 先取计数再查列表：后台 FIFO 保证计数先到，避免全归档库闪一帧首次空库。
        self.refresh_stats();
        self.request_query(true);
        self.translation_request_titles(cx);
        // 后台检查已关联的 Quiet 文档（不阻塞 UI）；只有假后端不参与。
        // 双向同步关闭时 begin_auto_sync 返回 None：不分配代次、不发扫描任务。
        // 网页演示版没有本地 Quiet / 磁盘，不在挂载链路发这类后台任务。
        #[cfg(not(target_family = "wasm"))]
        if !self.fake_backend {
            if let Some(sync_gen) = self.quiet_integration.begin_auto_sync() {
                self.bg.send(Job::QuietSyncScan { sync_gen });
            }
        }
        // Quiet 图库：换库后重置扫描结果；仓库引用来自设置，无需重扫（进入仓库时才扫）。
        self.quiet.reset_for_library();
        // 外部图片搜索结果与会话同步记录按库隔离，切库即清空。
        self.external_search.reset_for_library();
        // 外部仓库计数：重置后立刻从持久化缓存恢复，冷启动首帧即可显示右侧数字。
        self.quiet.repo_counts =
            state::quiet::persisted_repo_counts(&self.settings.quiet_repos);
        self.cancel_quiet_scan();
        for repo in &mut self.quiet.repos {
            repo.available =
                ui::quiet_gallery_view::external_repo_available(repo.kind, &repo.path);
        }
        // 库挂载完成后稍延迟后台低优先级快刷已接入外部仓库的图片数。
        self.schedule_external_repo_count_refresh(cx);
        self.start_bridge(&info.root, &info.id);
        // 正文副表：旧库升级后后台分批回填（可中断续跑），完成前正文组为空。
        // 网页演示版是内存演示库，没有旧库正文副表需要回填。
        // 主色元数据：旧版本条目同步在后台静默分批重算，不阻塞启动与前台浏览。
        #[cfg(not(target_family = "wasm"))]
        if !self.fake_backend {
            self.bg.send(Job::BodyBackfill);
            self.bg.send(Job::PaletteBackfill);
        }
        // 开发版测试样例：空白开发库自动补种（后台线程，失败静默，完成可关闭通知）。
        #[cfg(all(fullfold_dev_edition, not(target_family = "wasm")))]
        {
            self.dev_samples_state = "";
            if !self.fake_backend && self.showcase_scene.is_none() {
                if crate::edition::current().is_dev() {
                    let ffmpeg =
                        fullfold_core::dev_samples::find_ffmpeg(&crate::video_extras::engines_dir());
                    self.dev_samples_state = "seeding";
                    self.bg.send(bg::Job::SeedDevSamples { ffmpeg });
                } else {
                    self.dev_samples_state = "release-identity";
                }
            } else {
                self.dev_samples_state = "disabled";
            }
        }
        #[cfg(not(target_family = "wasm"))]
        let show_ext_guide = {
            // 换库后桥已重建：连接状态只能按新库的新桥 + 实际 token 重新判定，
            // 不能沿用旧库缓存的 pair_connected 误报已连接或跳过首次扩展引导。
            let connected = self.pair_connected_now();
            self.pair_connected = connected;
            ui::onboarding_guide::should_open_extension_guide(
                fresh_install,
                onboarding_new_lib,
                perf,
                connected,
            )
        };
        #[cfg(target_family = "wasm")]
        let show_ext_guide = {
            let _ = onboarding_new_lib;
            false
        };
        if show_ext_guide {
            self.open_extension_guide(false);
            self.grid_focus.focus(window, cx);
        } else if let Some(w) = &mut self.welcome {
            w.closing = true;
            w.anim.set(0.0);
            self.grid_focus.focus(window, cx);
        }
        self.cloud_sync_resume_pending_download(window, cx);
        self.maybe_show_crash_notice(cx);
    }

    // ---------- 本地桥（浏览器扩展） ----------

    /// 网页演示没有本地桥（浏览器扩展捕获不参与演示）。
    #[cfg(target_family = "wasm")]
    pub(crate) fn start_bridge(&mut self, _root: &std::path::Path, _lib_id: &str) {}

    /// 打开库后启动桥；换库时旧句柄 drop 自动停，失败只记状态不崩。
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn start_bridge(&mut self, root: &std::path::Path, lib_id: &str) {
        self.bridge = None;
        self.bridge_error = None;
        self.pair_prompt = None;
        self.pair_prompt_timer.invalidate();
        self.pair_connected = false;
        self.pair_conn_at = None;
        // 每个桥句柄只跟踪自己的库根。旧桥的在途请求不能改写成新库身份。
        self.bridge_status = std::sync::Arc::new(std::sync::Mutex::new(
            fullfold_bridge::BridgeStatus {
                library: Some(lib_id.to_string()),
                ..Default::default()
            },
        ));
        let pair_code = fullfold_bridge::generate_pair_code();
        let (capture_tx, capture_rx) =
            std::sync::mpsc::channel::<fullfold_bridge::CaptureRequest>();
        let (job_tx, pending) = self.bg.forwarder();
        let bridge_root = root.to_path_buf();
        let capture_status = self.bridge_status.clone();
        let _ = std::thread::Builder::new()
            .name("fullfold-bridge-relay".into())
            .spawn(move || {
                while let Ok(req) = capture_rx.recv() {
                    let Some(library_stamp) =
                        crate::video_bridge::bridge_library_stamp(&capture_status, &bridge_root)
                    else {
                        let _ = req.reply.send(Err(crate::i18n::t("尚未打开图库").into()));
                        continue;
                    };
                    pending.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if job_tx.send(Job::SaveCapture {
                        library_stamp,
                        payload: req.payload,
                        reply: req.reply,
                    }).is_err() {
                        pending.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
                        break;
                    }
                }
            });
        let status = self.bridge_status.clone();
        let shared_backend = self.bg.shared_backend.clone();
        struct AppBridgeProvider {
            status: std::sync::Arc<std::sync::Mutex<fullfold_bridge::BridgeStatus>>,
            backend: std::sync::Arc<std::sync::Mutex<Option<bg::SharedBackend>>>,
        }
        impl fullfold_bridge::StatusProvider for AppBridgeProvider {
            fn status(&self) -> fullfold_bridge::BridgeStatus {
                let mut st = self
                    .status
                    .lock()
                    .map(|s| s.clone())
                    .unwrap_or_default();
                if let Some(b) = self.backend.lock().ok().and_then(|g| g.clone()) {
                    if let Ok(fs) = b.folders_for(Some(ScopeFilter::Clips)) {
                        st.folders = fs
                            .into_iter()
                            .map(|f| fullfold_bridge::BridgeFolder {
                                id: f.id,
                                name: f.name,
                                parent: f.parent,
                                color: f.color,
                            })
                            .collect();
                    }
                    if let Ok(ts) = b.tags_for(Some(ScopeFilter::Clips)) {
                        st.tags = ts.into_iter().map(|t| t.name).collect();
                    }
                }
                st
            }
            fn check_url(&self, url: &str) -> Option<String> {
                let b = self.backend.lock().ok()?.clone()?;
                b.find_by_source_url(url).ok().flatten()
            }
        }
        let provider: std::sync::Arc<dyn fullfold_bridge::StatusProvider> =
            std::sync::Arc::new(AppBridgeProvider {
                status,
                backend: shared_backend,
            });
        let (port_start, port_end) = crate::edition::bridge_port_range();
        // 扩展「存视频」的真实消费者：桥线程只入队（202 语义），秒存由后台完成。
        let (video_jobs, video_pending) = self.bg.forwarder();
        let video_sink: std::sync::Arc<dyn fullfold_bridge::VideoCaptureSink> =
            std::sync::Arc::new(crate::video_bridge::AppVideoSink::new(
                video_jobs,
                video_pending,
                self.bridge_status.clone(),
                root.to_path_buf(),
            ));
        // 扩展「在 Fullfold 中打开」：经后台通道回主窗口定位条目。
        let (open_jobs, _open_pending) = self.bg.forwarder();
        let open_item: std::sync::Arc<dyn fullfold_bridge::OpenItemHandler> =
            std::sync::Arc::new(move |id: &str| {
                open_jobs
                    .send(Job::OpenItemFromBridge { id: id.to_string() })
                    .map_err(|_| crate::i18n::t("后台任务通道已关闭").to_string())
            });
        // 方案 A：自动配对请求到达时经后台通道推给主窗口顶部确认条。
        let (pair_jobs, _pair_pending) = self.bg.forwarder();
        let pair_sink: std::sync::Arc<dyn fullfold_bridge::PairRequestSink> =
            std::sync::Arc::new(move |request: &fullfold_bridge::PairRequestInfo| {
                let _ = pair_jobs.send(Job::BridgePairRequest {
                    request: request.clone(),
                });
            });
        let mut config = fullfold_bridge::BridgeConfig::new(pair_code, capture_tx, provider)
            .with_token_path(fullfold_bridge::token_path_for(root))
            .with_port_range(port_start, port_end)
            .with_edition(crate::edition::current().tag())
            .with_extension_version(
                crate::extension_version::bundled_version().map(str::to_string),
            )
            .with_min_extension_version(Some(
                crate::extension_version::MIN_COMPATIBLE_VERSION.to_string(),
            ))
            .with_video_sink(video_sink)
            .with_open_item(open_item)
            .with_pair_request_sink(pair_sink);
        // 插件版本按浏览器持久化在配置目录（正式版 `fullfold`，开发版 `fullfold-dev`），
        // 不写用户图库；下次启动的旧插件提醒据此判定。
        if let Some(path) = crate::extension_version::reports_path() {
            config = config.with_extension_reports_path(path);
        }
        match fullfold_bridge::start(config) {
            Ok(handle) => {
                println!("BRIDGE listening on {}", handle.addr());
                self.bridge = Some(handle);
            }
            Err(error) => {
                self.bridge_error = Some(crate::i18n::tf("本地桥启动失败：{error}", &[("error", format!("{}", error))]));
                self.notify_important(
                    "bridge-start",
                    crate::i18n::t("本地桥启动失败"),
                    crate::i18n::tf("浏览器扩展暂时无法连接：{error}", &[("error", format!("{}", error))]),
                    true,
                    // 插件连不上时直接落到「浏览器扩展」页，而不是让用户去连接页找。
                    Some(ui::notifications::NoticeAction::OpenExtension),
                );
            }
        }
    }

    /// 右上角按钮 / 顶栏 × 按钮 / Cmd(Ctrl)+I 共用的检查器开关。
    ///
    /// 两个空间都同步各自偏好并持久化：图库与剪藏的展开/收起状态跨启动记住。
    pub(crate) fn toggle_inspector(&mut self) {
        let was_collapsed = self.chrome.inspector_state.collapsed();
        let pref_changed = self.chrome.inspector_state.toggle(self.space);
        self.chrome.inspector_spring
            .set(self.chrome.inspector_state.target_width());
        if was_collapsed && !self.chrome.inspector_state.collapsed() {
            self.sync_clip_selection_with_reader();
            self.close_annotation_panel_for_inspector();
        }
        if pref_changed {
            self.save_preferences();
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
    }

    /// 打开信息栏时收起已展开的标注层：避免窄窗刚好跌出边注阈值时突然弹出标注抽屉。
    pub(crate) fn close_annotation_panel_for_inspector(&mut self) {
        if let Some(clip) = &mut self.clip_reader {
            if clip.annotations_open {
                clip.annotations_open = false;
                clip.anno_palette_id = None;
                clip.active_hl_pill_open = false;
                clip.peek_hl_id = None;
                clip.anno_sheet_scrolled_active_id = None;
                clip.margin_scrolled_active_id = None;
                clip.anno_drawer_anim.jump(0.0);
            }
        }
    }

    /// 显式展开或收起检查器，语义同 [`Self::toggle_inspector`]。
    pub(crate) fn set_inspector_open(&mut self, open: bool) {
        let was_collapsed = self.chrome.inspector_state.collapsed();
        let pref_changed = self.chrome.inspector_state.set_open(self.space, open);
        self.chrome.inspector_spring
            .set(self.chrome.inspector_state.target_width());
        if open && was_collapsed && !self.chrome.inspector_state.collapsed() {
            self.sync_clip_selection_with_reader();
            self.close_annotation_panel_for_inspector();
        }
        if pref_changed {
            self.save_preferences();
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
    }

    /// 剪藏：阅读栏还在展示文章、选中态却被清空时，把选中补回该文章。
    ///
    /// 剪藏三栏里「阅读栏显示哪篇」与「检查器显示哪篇」必须一致：`Esc` 清选区、
    /// 切空间后刷新列表（clear-on-apply）都只清选中而保留文章，不补回的话
    /// 展开悬浮检查器会显示「选择素材以查看详细信息」。
    pub(crate) fn sync_clip_selection_with_reader(&mut self) {
        let reader_id = self.clip_reader.as_ref().map(|c| c.id.clone());
        if !inspector_pref::needs_reader_selection(
            self.space,
            self.collection.selection.is_empty(),
            reader_id.is_some(),
        ) {
            return;
        }
        let Some(id) = reader_id else {
            return;
        };
        self.collection.anchor_ix = self.collection.items.iter().position(|i| i.id == id);
        self.collection.selection = vec![id];
        self.load_selection();
    }

    /// 统一 `E`：归档 / 取消归档当前选中项。
    ///
    /// 剪藏下若阅读区正打开文章而选中为空，先复用选区同步再归档。
    /// 全部选中项都已归档时执行「取消归档」，否则归档。
    pub(crate) fn archive_toggle_selection(&mut self, cx: &mut Context<Self>) {
        self.sync_clip_selection_with_reader();
        if self.collection.selection.is_empty() || self.selection_has_external() {
            return;
        }
        let ids = self.collection.selection.clone();
        let n = ids.len();
        // 状态来源：批量选中的完整条目、阅读区当前文章、以及单选缓存的 sel_item。
        // 单选走 `Job::Item` 只填 sel_item（sel_items 为空），漏掉它会让「已归档」
        // 条目在标签/文件夹/搜索结果等视图里按 E 再次归档而不是取消归档。
        let mut known: Vec<(ItemId, ItemStatus)> = self
            .collection.sel_items
            .iter()
            .map(|i| (i.id.clone(), i.status))
            .collect();
        if let Some(item) = self.clip_reader.as_ref().and_then(|c| c.item.as_ref()) {
            known.push((item.id.clone(), item.status));
        }
        if let Some((id, item, _)) = self.collection.sel_item.as_ref() {
            known.push((id.clone(), item.status));
        }
        let all_archived = selection_all_archived(&ids, &known, self.navigation.nav == NavSel::Archived);
        if all_archived {
            self.set_status_for(ids, ItemStatus::Filed, crate::i18n::tf("已取消归档 {n} 项", &[("n", format!("{}", n))]), cx);
        } else {
            self.set_status_for(ids, ItemStatus::Archived, crate::i18n::tf("已归档 {n} 项", &[("n", format!("{}", n))]), cx);
        }
    }

    /// 统一 `T` / `M`：为当前选中项打开标签 / 文件夹选择器。
    ///
    /// 选择器渲染在右侧检查器里：先补齐剪藏选区，再确保检查器展开。
    pub(crate) fn open_picker_for_selection(
        &mut self,
        tag: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sync_clip_selection_with_reader();
        if self.collection.selection.is_empty() || self.selection_has_external() {
            return;
        }
        self.navigation.context_menu = None;
        self.navigation.popup = None;
        // 从菜单/右键进入时原焦点随菜单项移除；交还根层，Esc 与快捷键立即可用。
        self.grid_focus.focus(window, cx);
        self.set_inspector_open(true);
        self.interaction.tag_picker_open = tag;
        self.interaction.folder_picker_open = !tag;
        cx.notify();
    }

    /// 当前库的 token 文件里是否仍有已配对授权（不依赖桥是否在线）。
    pub(crate) fn current_library_has_tokens(&self) -> bool {
        self.lib
            .as_ref()
            .map(|info| fullfold_bridge::token_path_for(&info.root))
            .is_some_and(|path| crate::extension_version::token_file_has_tokens(&path))
    }

    /// 当前打开库的真实显示名（与侧栏标题同源）；未打开库时回退应用名。
    pub(crate) fn library_display_name(&self) -> String {
        self.lib
            .as_ref()
            .map(|info| info.name.trim().to_string())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| crate::edition::current().app_name().to_string())
    }

    /// 已连接判定：桥未运行一律视为未连接；桥在运行按实际内存 token 判断，
    /// 不因残留 token 文件在无桥时误报连接正常。
    pub fn pair_connected_now(&mut self) -> bool {
        let bridge_running = self.bridge.is_some();
        let auth_remaining = self
            .bridge
            .as_ref()
            .is_some_and(|handle| handle.has_active_tokens());
        crate::extension_version::connection_ready(bridge_running, auth_remaining)
    }


}
