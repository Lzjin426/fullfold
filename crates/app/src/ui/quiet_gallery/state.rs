//! Quiet gallery state.

use super::*;
use crate::api::FolderId;
use crate::{AppSpace, Job, MarqueeDrag, MarqueeState, NavSel, ViewMode, BOTTOM_SAFE_H, MASONRY_BAND};

impl crate::state::quiet::QuietState {
    /// 核验即将显示的完整清单。当前画面可能已被后台刷新，快照只用于恢复画面。
    pub(crate) fn apple_known_limited_ids(&self, repo_id: &str) -> Option<Vec<String>> {
        let gallery = if self.loaded_repo.as_deref() == Some(repo_id)
            && let QuietGalleryPhase::Ready(gallery) = &self.phase
        {
            gallery
        } else {
            &self.memory.get(repo_id)?.gallery
        };
        Some(
            gallery
                .uncategorized
                .iter()
                .map(|image| image.source_id.clone())
                .collect(),
        )
    }
}

impl AppView {
    pub(crate) fn quiet_gallery_active(&self) -> bool {
        self.space == AppSpace::Gallery && matches!(self.navigation.nav, NavSel::QuietRepo(_))
    }

    /// 当前导航指向的仓库（不在 Quiet 仓库视图或仓库已被移除时为 None）。
    pub(crate) fn active_quiet_repo(&self) -> Option<&QuietRepo> {
        let NavSel::QuietRepo(id) = &self.navigation.nav else {
            return None;
        };
        self.quiet.repos.iter().find(|repo| &repo.id == id)
    }

    /// 进入仓库：首帧尽量复用内存快照（Eagle 不读也不写磁盘缓存），随后后台按需加载/增量扫描。
    ///
    /// 结果只落到发起请求的仓库：用户切走后返回的旧结果由调用方丢弃。
    pub(crate) fn request_quiet_repo_scan(&mut self, repo_id: &str) {
        self.request_quiet_repo_scan_inner(repo_id, false);
    }

    /// 用户显式刷新/重新扫描：Eagle 强制重读源库目录，其他仓库沿用原有增量扫描。
    pub(crate) fn request_quiet_repo_refresh(&mut self, repo_id: &str) {
        self.request_quiet_repo_scan_inner(repo_id, true);
    }

    fn request_quiet_repo_scan_inner(&mut self, repo_id: &str, force_reload: bool) {
        // 切换/重扫外部仓库：先停掉旧仓实况加载与原生播放，避免后台请求或视图残留。
        self.reset_apple_live_playback();
        self.quiet.apple.reset_recheck_hint();
        self.cancel_apple_auto_requests();
        // 刷新/重扫前清掉跨目录筛选，避免继续展示旧结果或数量。
        self.cancel_quiet_folder_filter_restoring();
        let Some(repo) = self
            .quiet
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .cloned()
        else {
            self.cancel_quiet_scan();
            self.quiet.phase = QuietGalleryPhase::Hidden;
            self.quiet.root = None;
            self.quiet.pending = false;
            self.quiet.loaded_repo = None;
            self.quiet.apple.active = false;
            self.quiet.scan_generation = self.quiet.scan_generation.wrapping_add(1);
            self.quiet.set_flat(Rc::new(Vec::new()));
            self.quiet.owners = Rc::new(HashMap::new());
            self.quiet.memory.remove(repo_id);
            self.quiet.external_tags.clear();
            self.quiet.folder_filter.reset();
            return;
        };
        let is_apple = repo.kind
            == fullfold_core::config::settings::ExternalRepoKind::ApplePhotos;
        let is_eagle = repo.kind == fullfold_core::config::settings::ExternalRepoKind::Eagle;
        if is_apple {
            // 重入 / 手动刷新 / 重扫：失效自动失败记忆，允许可见项重新受控补图。
            self.quiet.apple.invalidate_auto_failures();
            self.quiet.thumbs.clear_apple_failures();
        }
        if self.lib.is_none() || self.fake_backend || (self.is_fake && !is_apple) {
            self.cancel_quiet_scan();
            self.quiet.phase = QuietGalleryPhase::Hidden;
            self.quiet.root = None;
            self.quiet.pending = false;
            self.quiet.loaded_repo = None;
            self.quiet.apple.active = false;
            self.quiet.scan_generation = self.quiet.scan_generation.wrapping_add(1);
            self.quiet.external_tags.clear();
            self.quiet.folder_filter.reset();
            return;
        }
        let Some(lib) = &self.lib else {
            return;
        };
        let switching_repo = self.quiet.loaded_repo.as_deref() != Some(repo_id);
        let cache = fullfold_core::meta_dir(&lib.root)
            .join("cache")
            .join(quiet_repo_cache_name(repo_id));
        if switching_repo {
            self.quiet.thumbs.cancel_inflight();
            self.quiet.apple.cancel_preview_requests();
            self.quiet.apple.cancel_video_request();
        }
        // 立刻把活跃源切到目标仓，避免旧仓迟到结果按旧 apple.active 串台过滤。
        self.quiet.apple.active = is_apple;
        if is_apple {
            let epoch = crate::platform::apple_photos::foreground_epoch();
            let verified = crate::platform::apple_photos::active_foreground_epoch() == Some(epoch)
                && self.quiet.apple.entry_verified(epoch);
            if switching_repo {
                self.quiet.remember_active_snapshot();
            }
            if !verified {
                // 权限未核验 / 可能变化 / 范围未知：先隐藏旧内容，只做轻量核验。
                self.begin_apple_permission_check(repo_id);
                return;
            }
            // 同一前台会话且已证明授权与可见内容未变：切回复用快照与滚动位置。
            self.quiet.apple.permission_checked = true;
            self.quiet.apple.checking = None;
            self.quiet.apple.scan_epoch = epoch;
            let keep_current = !switching_repo
                && matches!(self.quiet.phase, QuietGalleryPhase::Ready(_));
            if !keep_current {
                if !self.quiet.restore_snapshot(repo_id) {
                    self.quiet.start_loading_repo(repo_id);
                }
            }
        }
        // Obsidian 每次扫描前重新解析默认附件目录：目录被移动/删除时自动回退整库，
        // 不把过期子目录写进设置，也不碰库里的任何文件。
        let scan_root = match repo.kind {
            fullfold_core::config::settings::ExternalRepoKind::Obsidian => {
                fullfold_core::external_source::obsidian_scan_root(Path::new(&repo.path))
            }
            _ => PathBuf::from(&repo.path),
        };
        // 同一仓库已有结果（手动刷新）时保留当前画面，只给轻柔刷新态；
        // 切换仓库优先命中内存快照，其次读磁盘缓存，只有全新且无缓存才进骨架态。
        if !is_apple {
            let eagle_offline = is_eagle
                && !crate::ui::quiet_gallery_view::eagle_repo_available(&repo.path);
            let keep_current = self.quiet.loaded_repo.as_deref() == Some(repo_id)
                && matches!(self.quiet.phase, QuietGalleryPhase::Ready(_));
            if eagle_offline {
                // 失效/离线的 Eagle 仓库：丢弃内存快照，绝不把旧画面当当前库展示。
                self.quiet.forget_repo(repo_id);
                self.quiet.start_loading_repo(repo_id);
            } else if keep_current {
                // 滚动位置随内存快照一起保鲜；后台无差异扫描不会重置它。
                self.quiet.remember_active_snapshot();
            } else {
                // Eagle 不读磁盘缓存；内存快照命中则直接复用，否则进骨架等待后台按需加载。
                let disk = if is_eagle || self.quiet.has_snapshot(repo_id) {
                    None
                } else {
                    fullfold_core::quiet_gallery::load_cached_gallery(&cache, &scan_root)
                };
                self.quiet.begin_repo(repo_id, disk);
            }
        }
        self.start_quiet_scan_job(repo_id, repo.kind, scan_root, cache, force_reload);
    }

    /// 启动一次新的 Quiet / 外部仓库扫描（先取消旧任务并推进代际）。
    fn start_quiet_scan_job(
        &mut self,
        repo_id: &str,
        kind: fullfold_core::config::settings::ExternalRepoKind,
        scan_root: PathBuf,
        cache: PathBuf,
        force_reload: bool,
    ) {
        let is_apple =
            kind == fullfold_core::config::settings::ExternalRepoKind::ApplePhotos;
        // 同一时刻只保留一条扫描：新请求先取消还在跑的旧任务并推进代际。
        self.reset_apple_live_playback();
        self.quiet.cancel_auto = false;
        self.cancel_quiet_scan();
        let generation = self.quiet.begin_scan_target(repo_id, is_apple);
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.quiet.scan_cancel = Some((repo_id.to_string(), cancel.clone()));
        if !is_apple {
            self.notices.show_quiet_scan();
        }
        self.bg.send(Job::QuietGalleryScan {
            repo_id: repo_id.to_string(),
            generation,
            root: scan_root,
            cache,
            kind,
            force_reload,
            cancel,
        });
    }

    /// 权限核验前隐藏旧画面并推进代际：保留会话快照仅供核验证明未变后恢复，
    /// 计数立即收起；核验通过前由 `apple_display_unverified` 全面遮挡。
    pub(crate) fn begin_apple_permission_check(&mut self, repo_id: &str) {
        self.reset_apple_live_playback();
        self.cancel_apple_auto_requests();
        self.quiet.apple.invalidate_auto_failures();
        self.quiet.thumbs.clear_apple_failures();
        let foreground = crate::platform::apple_photos::active_foreground_epoch();
        self.quiet.remember_active_snapshot();
        let previous = self.quiet.apple.permission;
        self.quiet.apple.permission_checked = false;
        self.quiet.apple.invalidate_content_verification();
        self.quiet.apple.checking = None;
        self.quiet.apple.reset_recheck_hint();
        self.quiet.cancel_auto = false;
        self.cancel_quiet_scan();
        self.quiet.start_loading_repo(repo_id);
        let Some(epoch) = foreground else {
            return;
        };
        self.quiet.apple.scan_epoch = epoch;
        let limited_ids = if previous.is_limited() {
            self.quiet.apple_known_limited_ids(repo_id)
        } else {
            None
        };
        let generation = self.quiet.begin_scan_target(repo_id, true);
        self.quiet.apple.checking = Some((epoch, generation));
        self.bg.send(Job::ApplePhotosCheck {
            repo_id: repo_id.to_string(),
            generation,
            epoch,
            previous,
            limited_ids,
        });
    }

    /// 权限变化 / 范围变化 / 范围未知之后重新派发一次全新扫描。
    /// 返回 `false` 表示仓库或图库不可用（调用方应收起画面）。
    pub(crate) fn dispatch_quiet_gallery_scan(&mut self, repo_id: &str) -> bool {
        let Some(repo) = self
            .quiet
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .cloned()
        else {
            return false;
        };
        let Some(lib) = &self.lib else {
            return false;
        };
        let cache = fullfold_core::meta_dir(&lib.root)
            .join("cache")
            .join(quiet_repo_cache_name(repo_id));
        let scan_root = match repo.kind {
            fullfold_core::config::settings::ExternalRepoKind::Obsidian => {
                fullfold_core::external_source::obsidian_scan_root(Path::new(&repo.path))
            }
            _ => PathBuf::from(&repo.path),
        };
        self.start_quiet_scan_job(repo_id, repo.kind, scan_root, cache, false);
        true
    }

    /// 取消正在进行（或排队中）的 Quiet 扫描；已完成的画面保留。
    pub(crate) fn cancel_quiet_scan(&mut self) {
        if let Some((_, flag)) = self.quiet.scan_cancel.take() {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.quiet.scan_generation = self.quiet.scan_generation.wrapping_add(1);
        self.quiet.scan_progress = None;
        self.quiet.pending = false;
        self.notices.remove_quiet_scan();
    }

    /// 用户手动点「停止扫描」：缓存刷新已有画面时保留当前结果，只停后台扫描；
    /// 首次扫描尚无内容时进入专属「已暂停」态，而不是误报没有仓库。
    pub(crate) fn stop_quiet_scan(&mut self) {
        let keep_current = matches!(self.quiet.phase, QuietGalleryPhase::Ready(_));
        self.quiet.cancel_auto = false;
        self.cancel_quiet_scan();
        if keep_current {
            self.show_notice(crate::i18n::t("已停止扫描，保留当前结果").into());
            return;
        }
        // 暂停后不再提供筛选结果或外部标签核对，避免留下永远“筛选中”的无效状态。
        self.cancel_quiet_folder_filter_restoring();
        self.quiet.external_tags.clear();
        self.quiet.phase = QuietGalleryPhase::Paused;
    }

    /// 扫描结果落地：无差异时保持原画面与滚动位置；有差异时平滑更新列表，
    /// 并只失效发生变化的缩略图（绝不清空整屏）。
    pub(crate) fn apply_quiet_gallery_scan(
        &mut self,
        repo_id: String,
        generation: u64,
        result: std::result::Result<crate::bg::QuietGalleryOutcome, String>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 代际号 / 目标仓任一不匹配：切仓库前的迟到结果静默丢弃，绝不串台。
        if !self.quiet.scan_result_is_current(&repo_id, generation) {
            return;
        }
        let target_is_apple = self
            .quiet
            .repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .is_some_and(|repo| {
                repo.kind == fullfold_core::config::settings::ExternalRepoKind::ApplePhotos
            });
        if target_is_apple != self.quiet.apple.active {
            return;
        }
        self.notices.remove_quiet_scan();
        self.quiet.pending = false;
        self.quiet.scan_cancel = None;
        self.quiet.scan_progress = None;
        self.quiet.count_scans_inflight.remove(&repo_id);
        match result {
            Ok(mut outcome) => {
                self.quiet.offline_notice = None;
                let skipped_links = outcome.skipped_links;
                #[cfg(feature = "devtools")]
                { self.devtools_hub.last_skipped_links = skipped_links; }
                self.quiet.eagle_folders = outcome.eagle_folders.take();
                if let Some(repo) = self.quiet.repos.iter_mut().find(|r| r.id == repo_id) {
                    repo.available = true;
                }
                if crate::state::quiet::apply_repo_count(
                    &mut self.quiet.repo_counts,
                    &repo_id,
                    outcome.gallery.total_images,
                ) && !target_is_apple {
                    self.persist_quiet_repos();
                }
                self.quiet.scan_ms = outcome.scan_ms;
                self.quiet.cache_used = outcome.cache_used;
                let prev_apple_ids: Option<std::collections::HashSet<String>> = target_is_apple
                    .then(|| match &self.quiet.phase {
                        QuietGalleryPhase::Ready(prev) => prev
                            .groups
                            .iter()
                            .flat_map(|g| g.images.iter())
                            .chain(prev.uncategorized.iter())
                            .map(|img| img.source_id.clone())
                            .collect(),
                        _ => std::collections::HashSet::new(),
                    });
                let next_apple_ids: Option<std::collections::HashSet<String>> = target_is_apple
                    .then(|| {
                        outcome
                            .gallery
                            .groups
                            .iter()
                            .flat_map(|g| g.images.iter())
                            .chain(outcome.gallery.uncategorized.iter())
                            .map(|img| img.source_id.clone())
                            .collect()
                    });
                // 无真实差异：不重排、不重建布局、不重置滚动（后台静默核对的关键）。
                let shows_skipped = skipped_links > 0;
                self.quiet
                    .commit_scan(&repo_id, outcome.root, outcome.gallery);
                if shows_skipped {
                    self.show_notice(crate::i18n::tf(
                        "已跳过 {count} 个链接或目录联接（不跟随到选定目录之外）",
                        &[("count", format!("{}", skipped_links))],
                    ));
                }
                if target_is_apple {
                    let unchanged = prev_apple_ids.is_some() && prev_apple_ids == next_apple_ids;
                    if !unchanged {
                        self.quiet.apple.clear_albums();
                    } else if let Some(sel) = self.quiet.apple.selected_album_id.as_deref()
                        && let Some(album) = self.quiet.apple.albums.iter().find(|a| a.id == sel)
                        && let Some(next_ids) = &next_apple_ids
                        && !album.asset_ids.iter().any(|id| next_ids.contains(id))
                    {
                        self.quiet.apple.selected_album_id = None;
                    }
                    self.ensure_apple_imported_fresh();
                    if let Some(present_ids) = &next_apple_ids {
                        self.sync_compare_apple_after_scan(present_ids, cx);
                    }
                }
                // 仓库刚完成一次真实扫描：失效本会话同步标记，下次外部搜索会重扫该来源
                // 以反映新增/改名/删除（增量更新）。
                self.external_search.synced_repos.remove(&repo_id);
                // 外部搜索结果双击跳转：等本仓库扫描落地后定位并打开目标图片一次。
                if let Some((pending_repo, rel)) = self.quiet.pending_reveal.clone()
                    && pending_repo == repo_id
                    && self.quiet_gallery_active()
                {
                    self.quiet.pending_reveal = None;
                    if let Some(ix) = self.quiet.index_by_key(&rel) {
                        self.quiet.selection = vec![rel.clone()];
                        self.quiet.anchor_rel = Some(rel);
                        self.open_quiet_detail(ix, cx);
                    }
                }
            }
            Err(message) => {
                self.quiet.eagle_folders = None;
                if target_is_apple {
                    self.discard_apple_photo_previews(cx);
                    self.quiet.prepare_apple_rescan(&repo_id);
                    self.quiet.phase = QuietGalleryPhase::Error(message);
                    cx.notify();
                    return;
                }
                // 目录被移动/删除：侧栏行转为失联态，可右键移除引用。
                let mut available = true;
                let mut eagle_repo = false;
                let mut preset_repo = false;
                if let Some(repo) = self.quiet.repos.iter_mut().find(|r| r.id == repo_id) {
                    eagle_repo =
                        repo.kind == fullfold_core::config::settings::ExternalRepoKind::Eagle;
                    preset_repo = repo.kind.is_local_preset();
                    repo.available =
                        crate::ui::quiet_gallery_view::external_repo_available(repo.kind, &repo.path);
                    available = repo.available;
                }
                if preset_repo && !available {
                    // 四类本地预设：保留侧栏入口与已有索引，温和灰态提示 + 重试连接。
                    self.preserve_list_for_offline_preset(&repo_id, message);
                    cx.notify();
                    return;
                }
                if eagle_repo {
                    // Eagle 失败（离线/损坏/不可读）：清掉该仓库内存快照，避免下次误命中旧目录。
                    self.quiet.forget_repo(&repo_id);
                }
                if !available {
                    // 根目录失联时清掉本会话同步标记：重新接盘后可经后台同步回包恢复可用状态。
                    self.external_search.synced_repos.remove(&repo_id);
                }
                // 目录仍在时，手动刷新失败保留正在看的画面，只给柔和提示；
                // 目录本身已失联或首帧失败才落错误态，绝不把已删除仓库的旧画面留在屏上。
                // Eagle 目录损坏/不可读时同样清屏：绝不继续展示过期目录快照。
                if available && !eagle_repo && matches!(self.quiet.phase, QuietGalleryPhase::Ready(_)) {
                    self.show_notice(crate::i18n::tf("刷新外部仓库失败：{message}", &[("message", format!("{}", message))]));
                } else {
                    self.quiet.root = None;
                    self.quiet.set_flat(Rc::new(Vec::new()));
                    self.quiet.owners = Rc::new(HashMap::new());
                    self.quiet.selection.clear();
                    self.quiet.anchor_rel = None;
                    self.quiet.external_tags.clear();
                    self.quiet.folder_filter.reset();
                    self.quiet.phase = QuietGalleryPhase::Error(message);
                    self.quiet.epoch += 1;
                    self.quiet.layout_key = (0, 0, self.quiet.epoch, 0);
                }
            }
        }
        cx.notify();
    }

    /// 「导入到图库」：走既有外部文件导入管线；`None` 目标 = 收件箱。
    /// 非 Apple 外部图片同时携带当前库记录的 Fullfold 标签（首次带上、重复只补缺）。
    pub(crate) fn import_quiet_image(
        &mut self,
        abs: PathBuf,
        folder: Option<FolderId>,
        cx: &mut Context<Self>,
    ) {
        if self.lib.is_none() {
            return;
        }
        let entry = self.quiet.index_by_abs(&abs).and_then(|ix| {
            let root = self.quiet.item_root(ix)?;
            let image = self.quiet.flat.get(ix)?;
            (image.abs_path(&root) == abs).then(|| (abs.clone(), root, image.rel.clone()))
        });
        if let Some(entry) = entry {
            self.start_external_import(vec![entry], folder);
        } else if self
            .active_quiet_repo()
            .is_some_and(|repo| repo.kind == fullfold_core::config::settings::ExternalRepoKind::Eagle)
        {
            self.show_notice(crate::i18n::t("Eagle 素材已失效或不在当前可见列表，未导入").to_string());
            return;
        } else {
            self.start_import_into(vec![crate::api::ImportSource::Paths(vec![abs])], folder);
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 批量「导入所选 N 张到图库」：一次任务导入，仍走同一套去重与进度。
    pub(crate) fn import_quiet_selection(
        &mut self,
        keys: Vec<String>,
        folder: Option<FolderId>,
        cx: &mut Context<Self>,
    ) {
        if self.lib.is_none() || keys.is_empty() {
            return;
        }
        if self.is_apple_repo_active() {
            self.import_apple_selection(keys, folder, cx);
            return;
        }
        let entries: Vec<(PathBuf, PathBuf, String)> = keys
            .iter()
            .filter_map(|key| {
                let ix = self.quiet.index_by_key(key)?;
                let root = self.quiet.item_root(ix)?;
                let image = self.quiet.flat.get(ix)?;
                Some((image.abs_path(&root), root, image.rel.clone()))
            })
            .collect();
        if entries.is_empty() {
            return;
        }
        let count = entries.len();
        self.start_external_import(entries, folder);
        self.show_notice(crate::i18n::tf("正在导入所选 {count} 张图片到图库…", &[("count", format!("{}", count))]));
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 卡片单击：普通点击单选、Ctrl/Cmd 点击切换、Shift 点击连选；双击进详情。
    pub(crate) fn on_quiet_card_click(
        &mut self,
        ix: usize,
        ev: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        if ev.button != MouseButton::Left {
            return;
        }
        let Some(item_key) = self.quiet.item_key(ix) else {
            return;
        };
        if self.quiet.flat.get(ix).is_none() {
            return;
        }
        if ev.click_count >= 2 {
            self.open_quiet_detail(ix, cx);
            return;
        }
        let mods = ev.modifiers;
        if mods.shift {
            let anchor = self
                .quiet
                .anchor_rel
                .as_deref()
                .and_then(|key| self.quiet.index_by_key(key))
                .unwrap_or(ix);
            let (lo, hi) = if anchor <= ix { (anchor, ix) } else { (ix, anchor) };
            self.quiet.selection = (lo..=hi)
                .filter_map(|i| self.quiet.item_key(i))
                .collect();
        } else if mods.control || mods.platform {
            if let Some(pos) = self
                .quiet
                .selection
                .iter()
                .position(|selected| selected == &item_key)
            {
                self.quiet.selection.remove(pos);
            } else {
                self.quiet.selection.push(item_key.clone());
                self.quiet.anchor_rel = Some(item_key);
            }
        } else {
            self.quiet.selection = vec![item_key.clone()];
            self.quiet.anchor_rel = Some(item_key);
        }
        if !self.quiet.selection.is_empty() {
            self.set_inspector_open(true);
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 点击空白：取消选中并结束框选。
    pub(crate) fn clear_quiet_selection(&mut self, cx: &mut Context<Self>) {
        self.quiet.marquee = None;
        self.quiet.marquee_anchor = None;
        if !self.quiet.selection.is_empty() {
            self.quiet.selection.clear();
            self.quiet.anchor_rel = None;
            cx.notify();
        }
    }

    /// 框选命中测试（内容坐标，y 已含滚动偏移）。
    pub(crate) fn quiet_marquee_hits(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> Vec<String> {
        if x1 <= x0 || y1 <= y0 || self.quiet.flat.is_empty() {
            return Vec::new();
        }
        let (mode, cols, tile_w) = (
            self.quiet.layout_key.0,
            self.quiet.layout_key.1.max(1),
            self.quiet.layout_key.3 as f32 / 2.0,
        );
        let hit = |x: f32, y: f32, w: f32, h: f32| x < x1 && x + w > x0 && y < y1 && y + h > y0;
        let mut out = Vec::new();
        let top_h = self.quiet_top_safe();
        match mode {
            0 => {
                for card in self.quiet.masonry.iter() {
                    if hit(card.x, card.y, tile_w, card.h) {
                        if let Some(key) = self.quiet.item_key(card.ix) {
                            out.push(key);
                        }
                    }
                }
            }
            1 => {
                let row_h = quiet_row_tile_h(self.navigation.tile_scale);
                let rows = build_flat_rows(self.quiet.flat.len(), cols);
                for (row_ix, row) in rows.iter().enumerate() {
                    let ry = top_h + row_ix as f32 * (row_h + super::QUIET_CARD_GAP);
                    if !hit(0.0, ry, tile_w * cols as f32, row_h) {
                        continue;
                    }
                    for c in 0..cols {
                        let ix = row.start + c;
                        let Some(key) = self.quiet.item_key(ix) else {
                            break;
                        };
                        let cx0 = c as f32 * (tile_w + super::QUIET_CARD_GAP);
                        if hit(cx0, ry, tile_w, row_h) {
                            out.push(key);
                        }
                    }
                }
            }
            _ => {
                let row_h = super::QUIET_LIST_ROW_H;
                let first = (((y0 - top_h) / row_h).floor().max(0.0)) as usize;
                let last = (((y1 - top_h) / row_h).ceil().max(0.0)) as usize;
                for ix in first..=last.min(self.quiet.flat.len().saturating_sub(1)) {
                    let ry = top_h + ix as f32 * row_h;
                    if hit(0.0, ry, 10_000.0, row_h)
                        && let Some(key) = self.quiet.item_key(ix)
                    {
                        out.push(key);
                    }
                }
            }
        }
        out
    }

    /// 框选拖拽：窗口坐标换算内容坐标，实时选中经过的卡片。
    pub(crate) fn on_quiet_drag_move(
        &mut self,
        ev: &DragMoveEvent<MarqueeDrag>,
        cx: &mut Context<Self>,
    ) {
        let Some((anchor, base)) = self.quiet.marquee_anchor.clone() else {
            return;
        };
        let bounds = ev.bounds;
        let pos = ev.event.position;
        let width = bounds.size.width.as_f32().max(1.0);
        let height = bounds.size.height.as_f32().max(1.0);
        let local = |p: Point<Pixels>| {
            (
                (p.x - bounds.origin.x).as_f32().clamp(0.0, width),
                (p.y - bounds.origin.y).as_f32().clamp(0.0, height),
            )
        };
        let (sx, sy) = local(anchor);
        let (px_, py) = local(pos);
        let scroll_top = (-self.quiet.scroll.offset().y.as_f32()).max(0.0);
        let x0 = sx.min(px_);
        let x1 = sx.max(px_);
        let y0 = sy.min(py) + scroll_top;
        let y1 = sy.max(py) + scroll_top;
        let hits = self.quiet_marquee_hits(x0, y0, x1, y1);
        let base_set: std::collections::HashSet<&str> =
            base.iter().map(String::as_str).collect();
        let hit_set: std::collections::HashSet<&str> =
            hits.iter().map(String::as_str).collect();
        let next: Vec<String> = (0..self.quiet.flat.len())
            .filter_map(|ix| self.quiet.item_key(ix))
            .filter(|key| base_set.contains(key.as_str()) || hit_set.contains(key.as_str()))
            .collect();
        let changed = next != self.quiet.selection;
        self.quiet.selection = next;
        self.quiet.marquee = Some(MarqueeState {
            start: anchor,
            current: pos,
            bounds,
            active: true,
        });
        if changed {
            cx.notify();
        }
    }

    /// 框选结束：清选框并同步信息栏（含空选）。
    pub(crate) fn finish_quiet_marquee(&mut self, cx: &mut Context<Self>) {
        let was_active = self.quiet.marquee.as_ref().map(|m| m.active).unwrap_or(false);
        self.quiet.marquee = None;
        self.quiet.marquee_anchor = None;
        if was_active {
            if !self.quiet.selection.is_empty() {
                self.set_inspector_open(true);
            }
            cx.notify();
        }
    }

    pub(super) fn sync_quiet_layout(&mut self) {
        let mode = match self.navigation.view_mode {
            ViewMode::Waterfall => 0u8,
            ViewMode::Rows => 1u8,
            ViewMode::List => 2u8,
        };
        let (_, cols, tile_w) =
            quiet_layout_metrics(self.collection.content_w, mode, self.navigation.tile_scale);
        let key = (mode, cols, self.quiet.epoch, (tile_w * 2.0) as u32);
        if self.quiet.layout_key == key {
            return;
        }
        self.quiet.layout_key = key;
        let total = self.quiet.flat.len();
        let top_h = self.quiet_top_safe();
        let mut rows: Vec<QuietFlatRow> = Vec::new();
        let mut sizes: Vec<Size<Pixels>> = Vec::new();
        match mode {
            0 => {
                let masonry = build_quiet_masonry(&self.quiet.flat, cols, tile_w, top_h);
                let band_count = masonry.bands.len().max(1);
                for i in 0..band_count {
                    rows.push(QuietFlatRow { start: i });
                    let h = if i + 1 == band_count {
                        (masonry.total_h - i as f32 * MASONRY_BAND).max(1.0)
                    } else {
                        MASONRY_BAND
                    };
                    sizes.push(size(px(self.collection.content_w), px(h)));
                }
                self.quiet.masonry = Rc::new(masonry.cards);
                self.quiet.bands = Rc::new(masonry.bands);
            }
            _ => {
                let plan = build_quiet_rows(total, mode, cols, self.navigation.tile_scale, top_h);
                let mut next = 0usize;
                for (h, count) in plan {
                    if count == usize::MAX {
                        rows.push(QuietFlatRow { start: usize::MAX });
                    } else {
                        rows.push(QuietFlatRow { start: next });
                        next += count;
                    }
                    sizes.push(size(px(self.collection.content_w), px(h)));
                }
                self.quiet.masonry = Rc::new(Vec::new());
                self.quiet.bands = Rc::new(Vec::new());
            }
        }
        let _ = BOTTOM_SAFE_H;
        self.quiet.rows = Rc::new(rows);
        self.quiet.sizes = Rc::new(sizes);
        // 新布局落地后再恢复滚动：内存快照 / 扫描刷新都走这里，画面不会先跳到顶部。
        if let Some(y) = self.quiet.pending_scroll_y.take() {
            if y.is_finite() && y > 1.0 {
                self.quiet.scroll.set_offset(point(px(0.), px(-y)));
            } else {
                self.quiet.scroll.set_offset(point(px(0.), px(0.)));
            }
        }
    }
}
