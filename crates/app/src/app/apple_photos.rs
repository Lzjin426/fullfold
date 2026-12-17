//! Apple / iCloud 照片只读外部源与预览层视频播放的主窗口协调动作。

use crate::bg::{AppleFetchOutcome, AppleImportItem};
use crate::state::quiet::{ApplePreviewPhase, AppleVideoPhase};
use crate::*;
use super::preview_media::PreviewVideoTarget;

/// Apple 照片高清预览的叠加提示。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PreviewImageNotice {
    Loading,
    CloudOffline,
    Failed(String),
}

impl AppView {
    fn apple_cache_base(&self) -> Option<PathBuf> {
        let lib = self.lib.as_ref()?;
        Some(fullfold_core::meta_dir(&lib.root).join("cache"))
    }

    fn apple_preview_cache_path(&self, local_id: &str) -> Option<PathBuf> {
        let base = self.apple_cache_base()?;
        let hash = crate::platform::apple_photos::id_hash_hex(local_id);
        Some(
            base.join("apple-photos")
                .join("previews")
                .join(format!("{hash}.jpg")),
        )
    }

    pub(super) fn apple_video_cache_path(&self, local_id: &str, filename: &str) -> Option<PathBuf> {
        let base = self.apple_cache_base()?;
        let hash = crate::platform::apple_photos::id_hash_hex(local_id);
        let ext = filename
            .rsplit_once('.')
            .map(|(_, ext)| ext.to_ascii_lowercase())
            .filter(|ext| fullfold_core::quiet_gallery::is_video_ext(ext))
            .unwrap_or_else(|| "mov".to_string());
        Some(
            base.join("apple-photos")
                .join("videos")
                .join(format!("{hash}.{ext}")),
        )
    }

    pub(super) fn library_item_dir(&self, item: &fullfold_core::ItemSummary) -> Option<PathBuf> {
        let lib = self.lib.as_ref()?;
        let dt = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(item.added_at)?;
        Some(
            lib.root
                .join(dt.format("%Y").to_string())
                .join(dt.format("%Y-%m").to_string())
                .join(&item.id),
        )
    }

    /// 取消当前 Apple 照片高清预览请求（切图 / 关预览 / 切仓库）。
    pub(crate) fn cancel_apple_preview_tasks(&mut self) {
        self.quiet.apple.cancel_preview_requests();
    }

    /// 取消当前 Apple 视频按需下载请求。
    pub(crate) fn cancel_apple_video_task(&mut self) {
        self.quiet.apple.cancel_video_request();
    }

    /// 同时取消 Apple 预览与视频后台任务（关闭预览 / 切换仓库）。
    pub(crate) fn cancel_apple_tasks(&mut self) {
        self.cancel_apple_preview_tasks();
        self.cancel_apple_video_task();
    }

    /// 预览切换后同步取消不再是当前 Apple 照片的旧高清请求。
    pub(crate) fn sync_apple_preview_cancel(&mut self, index: usize) {
        let active = if self.preview_source() == PreviewSource::Quiet {
            self.quiet
                .flat
                .get(index)
                .filter(|image| image.is_apple_photo() && !image.is_video)
                .map(|image| image.source_id.clone())
        } else {
            None
        };
        if self.quiet.apple.preview_active_local_id != active {
            self.quiet.apple.cancel_preview_requests();
            self.quiet.apple.preview_active_local_id = active;
        }
    }

    /// 记录当前待准备播放的 Apple 视频 localIdentifier；切走时取消旧下载。
    pub(crate) fn focus_apple_video_request(&mut self, local_id: Option<&str>) {
        if self.quiet.apple.video_active_local_id.as_deref() != local_id {
            self.quiet.apple.cancel_video_request();
            self.quiet.apple.video_active_local_id = local_id.map(str::to_string);
        }
    }

    /// 发起 Apple 视频按需原件下载（带代际号和取消开关）。
    pub(crate) fn start_apple_video_prepare(
        &mut self,
        local_id: String,
        filename: String,
        dest: PathBuf,
    ) {
        let (generation, cancel) = self.quiet.apple.begin_video_request();
        self.quiet.apple.video_active_local_id = Some(local_id.clone());
        self.quiet
            .apple
            .videos
            .insert(local_id.clone(), AppleVideoPhase::Preparing);
        self.bg.send(Job::ApplePhotosVideoPrepare {
            local_id,
            filename,
            dest,
            generation,
            cancel,
        });
    }

    // ---------- 外部仓库接入与权限 ----------

    /// 侧栏「external +」→ Apple / iCloud 照片：已挂载则聚焦现有条目并轻提示。
    pub(crate) fn mount_apple_photos_repo(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !crate::platform::apple_photos::supported() {
            self.show_notice(crate::i18n::t("仅 macOS 支持 Apple / iCloud 照片").into());
            cx.notify();
            return;
        }
        let kind = fullfold_core::config::settings::ExternalRepoKind::ApplePhotos;
        let path = fullfold_core::config::settings::APPLE_PHOTOS_REPO_PATH;
        let name = crate::i18n::t("Apple / iCloud 照片");
        let (ix, added) = crate::ui::quiet_gallery_view::push_quiet_repo(
            &mut self.quiet.repos,
            kind,
            name,
            path,
        );
        self.persist_quiet_repos();
        let id = self.quiet.repos[ix].id.clone();
        self.close_popup();
        if self.space != AppSpace::Gallery {
            self.set_space(AppSpace::Gallery, window, cx);
        }
        if added {
            self.start_quiet_row_entrance(&id, cx);
        }
        self.set_nav(NavSel::QuietRepo(id), window, cx);
        self.show_notice(if added {
            crate::i18n::t("已接入「Apple / iCloud 照片」（只读，不改原相册）").to_string()
        } else {
            crate::i18n::t("「Apple / iCloud 照片」已在侧栏").to_string()
        });
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 「连接 Apple 照片」：触发系统授权弹窗（等待期间禁用重复点击）。
    pub(crate) fn request_apple_photos_permission(&mut self, cx: &mut Context<Self>) {
        if self.quiet.apple.auth_pending {
            return;
        }
        self.quiet.apple.auth_pending = true;
        self.bg.send(Job::ApplePhotosRequestPermission);
        cx.notify();
    }

    /// 重新查询授权状态（从系统设置返回后点「重新检查」）。
    pub(crate) fn refresh_apple_photos_status(&mut self, cx: &mut Context<Self>) {
        if !self.quiet.apple.auth_pending && !self.quiet.pending
            && self.modal.overlay.is_none()
            && let Some(repo) = self.active_quiet_repo()
            && repo.kind == fullfold_core::config::settings::ExternalRepoKind::ApplePhotos
        {
            let id = repo.id.clone();
            self.request_quiet_repo_scan(&id);
        }
        cx.notify();
    }

    pub(crate) fn recheck_apple_photos_on_activation(&mut self, cx: &mut Context<Self>) {
        if self.quiet.apple.auth_pending {
            return;
        }
        if !self.is_apple_repo_active() {
            self.quiet.apple.recheck_on_activation = false;
            return;
        }
        let Some(repo_id) = self.active_quiet_repo().map(|repo| repo.id.clone()) else {
            return;
        };
        if std::mem::take(&mut self.quiet.apple.recheck_on_activation) {
            // 从系统设置返回时范围/内容可能已变化，即使前台代际或权限枚举相同，
            // 也必须隐藏旧画面并重新做轻量核验；核验证明未变前不复用旧清单。
            self.discard_apple_photo_previews();
            self.begin_apple_permission_check(&repo_id);
            self.arm_apple_recheck_hint(cx);
            cx.notify();
            return;
        }

        let Some(epoch) = crate::platform::apple_photos::active_foreground_epoch() else {
            return;
        };
        let generation = self.quiet.scan_generation;
        if self.quiet.apple.checked_epoch == epoch
            || self.quiet.apple.checking == Some((epoch, generation))
            || (self.quiet.pending && self.quiet.apple.scan_epoch == epoch)
        {
            return;
        }
        let previous = self.quiet.apple.permission;
        let limited_ids = if previous.is_limited() {
            self.quiet.apple_known_limited_ids(&repo_id)
        } else {
            None
        };
        self.quiet.apple.checking = Some((epoch, generation));
        self.bg.send(Job::ApplePhotosCheck {
            repo_id, generation, epoch, previous, limited_ids,
        });
        self.arm_apple_recheck_hint(cx);
        cx.notify();
    }

    pub(crate) fn apple_content_unverified(&self) -> bool {
        self.is_apple_repo_active()
            && crate::platform::apple_photos::active_foreground_epoch()
                .is_none_or(|epoch| self.quiet.apple.content_unverified(true, epoch))
    }

    pub(crate) fn discard_apple_photo_previews(&mut self) {
        self.dismiss_preview_immediately();
        self.quiet.apple.previews.clear();
        self.quiet.apple.videos.clear();
        self.quiet.thumbs.clear();
    }

    pub(crate) fn settle_apple_permission(
        &mut self,
        repo_id: &str,
        permission: fullfold_core::apple_photos::PhotoPermission,
    ) {
        self.discard_apple_photo_previews();
        self.cancel_quiet_scan();
        // 权限变化 / 撤权 / 范围变化或未知：旧列表、快照、计数、详情与预览全部收回，
        // 并在新扫描结果落地前保持 unverified，绝不提前开放旧遮挡。
        self.quiet.prepare_apple_rescan(repo_id);
        self.quiet.apple.permission = permission;
        self.quiet.apple.permission_checked = true;
        self.quiet.apple.checking = None;
        let epoch = crate::platform::apple_photos::foreground_epoch();
        self.quiet.apple.scan_epoch = epoch;
        self.quiet.apple.invalidate_content_verification();
        if permission.can_read() {
            if self.dispatch_quiet_gallery_scan(repo_id) {
                return;
            }
            self.quiet.phase = ui::quiet_gallery_view::QuietGalleryPhase::Hidden;
            self.quiet.apple.active = false;
            self.quiet.apple.checked_epoch = epoch;
        } else {
            self.quiet.phase = ui::quiet_gallery_view::QuietGalleryPhase::Hidden;
            self.quiet.apple.checked_epoch = epoch;
        }
    }

    /// 打开系统设置 → 隐私与安全性 → 照片。
    pub(crate) fn open_apple_photos_settings(&mut self, cx: &mut Context<Self>) {
        match crate::platform::shell::open_photos_privacy_settings() {
            Ok(()) => self.quiet.apple.recheck_on_activation = true,
            Err(err) => self.show_notice(crate::i18n::tf(
                "无法打开系统设置：{err}",
                &[("err", format!("{}", err))],
            )),
        }
        cx.notify();
    }

    /// 权限状态更新落地：可读则自动开始/刷新扫描；被拒则清空扫描保持引导卡。
    pub(crate) fn apply_apple_photos_status(
        &mut self,
        status: fullfold_core::apple_photos::PhotoPermission,
        cx: &mut Context<Self>,
    ) {
        self.quiet.apple.permission = status;
        self.quiet.apple.permission_checked = true;
        self.quiet.apple.auth_pending = false;
        self.quiet.apple.checking = None;
        self.quiet.apple.reset_recheck_hint();
        self.quiet.apple.invalidate_content_verification();
        if self.quiet.apple.recheck_on_activation {
            self.recheck_apple_photos_on_activation(cx);
        } else {
            self.refresh_apple_photos_status(cx);
        }
    }

    /// 顶部固定视图切换：全部照片 / 个人收藏。
    pub(crate) fn switch_apple_view(
        &mut self,
        view: fullfold_core::apple_photos::ApplePhotosView,
        cx: &mut Context<Self>,
    ) {
        if !self.quiet.set_apple_view(view) {
            return;
        }
        if self.modal.overlay.is_some() {
            self.dismiss_preview_immediately();
        }
        cx.notify();
    }

    // ---------- 导入到本地图库 ----------

    pub(crate) fn is_apple_repo_active(&self) -> bool {
        self.quiet.apple.active
            && self
                .active_quiet_repo()
                .is_some_and(|repo| repo.kind == fullfold_core::config::settings::ExternalRepoKind::ApplePhotos)
    }

    pub(crate) fn start_apple_import(
        &mut self,
        items: Vec<AppleImportItem>,
        folder: Option<FolderId>,
        cx: &mut Context<Self>,
    ) {
        if self.lib.is_none() || items.is_empty() || self.apple_content_unverified() {
            return;
        }
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.interaction.import = Some(ImportAnim {
            progress: 0.0,
            target: 0.02,
            cancel: cancel.clone(),
            started_at: Instant::now(),
            done: 0,
            total: 0,
            cancelling: false,
        });
        self.interaction.import_hint = None;
        self.bg.send(Job::ApplePhotosImport {
            items,
            folder,
            cancel,
        });
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    pub(crate) fn import_apple_by_local_id(
        &mut self,
        local_id: &str,
        folder: Option<FolderId>,
        cx: &mut Context<Self>,
    ) {
        let Some(image) = self
            .quiet
            .flat
            .iter()
            .find(|image| image.source_id == local_id)
            .cloned()
        else {
            return;
        };
        let name = image.name.clone();
        let item = AppleImportItem {
            local_id: local_id.to_string(),
            filename: image.name.clone(),
            is_video: image.is_video,
            duration_ms: image.duration_ms,
            width: image.width,
            height: image.height,
        };
        self.start_apple_import(vec![item], folder, cx);
        self.show_notice(crate::i18n::tf(
            "正在从 Apple 照片导入「{name}」…",
            &[("name", name)],
        ));
    }

    pub(crate) fn open_apple_import_menu(
        &mut self,
        local_id: String,
        name: String,
        is_video: bool,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.show_context_menu(ContextMenu {
            kind: ContextMenuKind::AppleImage {
                local_id,
                name,
                is_video,
            },
            pos,
        });
    }

    /// Apple 照片多选批量导入：复用既有批量菜单（`QuietBatch`）与导入流程。
    pub(crate) fn import_apple_selection(
        &mut self,
        rels: Vec<String>,
        folder: Option<FolderId>,
        cx: &mut Context<Self>,
    ) {
        let items: Vec<AppleImportItem> = self
            .quiet
            .flat
            .iter()
            .filter(|image| rels.iter().any(|rel| rel == &image.rel))
            .map(|image| AppleImportItem {
                local_id: image.source_id.clone(),
                filename: image.name.clone(),
                is_video: image.is_video,
                duration_ms: image.duration_ms,
                width: image.width,
                height: image.height,
            })
            .collect();
        if items.is_empty() {
            return;
        }
        let count = items.len();
        self.start_apple_import(items, folder, cx);
        self.show_notice(crate::i18n::tf(
            "正在导入所选 {count} 项到图库…",
            &[("count", format!("{}", count))],
        ));
    }

    // ---------- 高清预览与视频代理 ----------

    pub(crate) fn request_apple_preview(&mut self, local_id: &str, width: u32, height: u32) {
        let Some(dest) = self.apple_preview_cache_path(local_id) else {
            return;
        };
        if let Some(ApplePreviewPhase::Ready(path)) = self.quiet.apple.previews.get(local_id) {
            if path.is_file() {
                return;
            }
        }
        if dest.is_file() {
            self.quiet
                .apple
                .previews
                .insert(local_id.to_string(), ApplePreviewPhase::Ready(dest));
            return;
        }
        if self.quiet.apple.preview_active_local_id.as_deref() != Some(local_id) {
            self.quiet.apple.cancel_preview_requests();
            self.quiet.apple.preview_active_local_id = Some(local_id.to_string());
        }
        if matches!(
            self.quiet.apple.previews.get(local_id),
            Some(ApplePreviewPhase::Loading)
                | Some(ApplePreviewPhase::CloudOnly)
                | Some(ApplePreviewPhase::Failed(_))
        ) {
            return;
        }
        let (generation, cancel) = self.quiet.apple.begin_preview_request();
        self.quiet.apple.preview_active_local_id = Some(local_id.to_string());
        self.quiet
            .apple
            .previews
            .insert(local_id.to_string(), ApplePreviewPhase::Loading);
        self.bg.send(Job::ApplePhotosPreview {
            local_id: local_id.to_string(),
            width: width.max(1),
            height: height.max(1),
            dest,
            generation,
            cancel,
        });
    }

    /// Apple 照片高清预览资源状态：本地先铺 512 缩略图，高清到达无缝替换；离线保持缩略图。
    pub(crate) fn quiet_apple_preview_state(&mut self, index: usize) -> PreviewAssetState {
        let Some(image) = self.quiet.flat.get(index).cloned() else {
            return PreviewAssetState::Placeholder;
        };
        let Some(root) = self.quiet.root.clone() else {
            return PreviewAssetState::Missing(crate::i18n::t("外部仓库目录当前不可用").into());
        };
        let local_id = image.source_id.clone();
        self.request_apple_preview(&local_id, image.width, image.height);
        let phase = self.quiet.apple.previews.get(&local_id).cloned();
        let key = (image.thumb_source(&root), 512);
        let thumb = if let Some(path) = self.quiet.thumbs.get(&key) {
            Some(path)
        } else {
            self.quiet.thumbs.request_pinned(&key, &self.bg);
            None
        };
        match phase {
            Some(ApplePreviewPhase::Ready(path)) => {
                let underlay = thumb.filter(|preview| preview != &path);
                PreviewAssetState::Ready {
                    path,
                    underlay,
                }
            }
            Some(ApplePreviewPhase::Loading) | None => match thumb {
                Some(path) => PreviewAssetState::Ready {
                    path,
                    underlay: None,
                },
                None => PreviewAssetState::Loading,
            },
            Some(ApplePreviewPhase::CloudOnly) => match thumb {
                Some(path) => PreviewAssetState::Ready {
                    path,
                    underlay: None,
                },
                None => PreviewAssetState::Missing(
                    crate::i18n::t(CLOUD_OFFLINE_MESSAGE).to_string(),
                ),
            },
            Some(ApplePreviewPhase::Failed(message)) => match thumb {
                Some(path) => PreviewAssetState::Ready {
                    path,
                    underlay: None,
                },
                None => PreviewAssetState::Missing(message),
            },
            Some(ApplePreviewPhase::Idle) => PreviewAssetState::Loading,
        }
    }

    pub(crate) fn apply_apple_preview_result(
        &mut self,
        local_id: String,
        generation: u64,
        result: AppleFetchOutcome,
        cx: &mut Context<Self>,
    ) {
        if !self.quiet.apple.apply_preview_result(local_id, generation, result) {
            return;
        }
        cx.notify();
    }

    pub(crate) fn apply_apple_video_prepared(
        &mut self,
        local_id: String,
        generation: u64,
        result: AppleFetchOutcome,
        cx: &mut Context<Self>,
    ) {
        if !self
            .quiet
            .apple
            .apply_video_result(local_id.clone(), generation, result)
        {
            return;
        }
        if let Some(AppleVideoPhase::Ready(path)) = self.quiet.apple.videos.get(&local_id).cloned() {
            if let Some(index) = self
                .modal
                .overlay
                .as_ref()
                .map(|overlay| overlay.index)
            {
                if let Some(PreviewVideoTarget::Apple {
                    local_id: current,
                    filename,
                }) = self.preview_video_target(index)
                {
                    if current == local_id {
                        self.activate_apple_preview_video(&local_id, &filename, &path);
                    }
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn retry_apple_preview(&mut self, cx: &mut Context<Self>) {
        let Some(index) = self.modal.overlay.as_ref().map(|ov| ov.index) else {
            return;
        };
        let Some(local_id) = self.quiet.flat.get(index).and_then(|image| {
            if image.is_apple_photo() && !image.is_video {
                Some((image.source_id.clone(), image.width, image.height))
            } else {
                None
            }
        }) else {
            return;
        };
        if let Some(dest) = self.apple_preview_cache_path(&local_id.0) {
            let _ = std::fs::remove_file(dest);
        }
        self.quiet.apple.cancel_preview_requests();
        self.quiet.apple.previews.remove(&local_id.0);
        self.request_apple_preview(&local_id.0, local_id.1, local_id.2);
        cx.notify();
    }

    pub(crate) fn retry_apple_video(&mut self, cx: &mut Context<Self>) {
        let Some(index) = self.modal.overlay.as_ref().map(|ov| ov.index) else {
            return;
        };
        let Some(PreviewVideoTarget::Apple { local_id, .. }) = self.preview_video_target(index)
        else {
            return;
        };
        self.stop_standalone_playback();
        self.quiet.apple.cancel_video_request();
        if let Some(AppleVideoPhase::Ready(path)) = self.quiet.apple.videos.remove(&local_id) {
            let _ = std::fs::remove_file(path);
        }
        if let Some(PreviewVideoTarget::Apple { filename, .. }) = self.preview_video_target(index) {
            if let Some(dest) = self.apple_video_cache_path(&local_id, &filename) {
                let _ = std::fs::remove_file(dest);
            }
        }
        self.prepare_preview_media(index);
        cx.notify();
    }

    /// 当前 Apple 图片预览的叠加提示（加载高清 / 离线 / 失败）。
    pub(crate) fn preview_image_notice(&self, index: usize) -> Option<PreviewImageNotice> {
        if self.preview_source() != PreviewSource::Quiet {
            return None;
        }
        let image = self.quiet.flat.get(index)?;
        if image.is_video || !image.is_apple_photo() {
            return None;
        }
        match self.quiet.apple.previews.get(&image.source_id) {
            Some(ApplePreviewPhase::Loading) => Some(PreviewImageNotice::Loading),
            Some(ApplePreviewPhase::CloudOnly) => Some(PreviewImageNotice::CloudOffline),
            Some(ApplePreviewPhase::Failed(message)) => {
                Some(PreviewImageNotice::Failed(message.clone()))
            }
            _ => None,
        }
    }

    /// 当前预览的 Apple 图片源（若适用），供资源状态机与重试共用。
    pub(crate) fn apple_quiet_image_at(&self, index: usize) -> Option<fullfold_core::quiet_gallery::QuietImage> {
        if self.preview_source() != PreviewSource::Quiet {
            return None;
        }
        let image = self.quiet.flat.get(index)?.clone();
        image.is_apple_photo().then_some(image)
    }

    /// 内部辅助：没有授权时返回 true，供 UI 渲染权限引导卡。
    pub(crate) fn apple_permission_blocked(&self) -> bool {
        self.is_apple_repo_active() && !self.quiet.apple.permission.can_read()
    }
}

/// 供测试与其他模块复用的离线提示文案 key。
pub(crate) const CLOUD_OFFLINE_MESSAGE: &str = "原件在 iCloud 云端，联网后可查看或播放";
