//! iCloud 照片实况（Live Photo）大图预览协调：点击 Live 标识后按需导出伴生视频、
//! 复用预览舞台原生播放器原位播放，播完 / 停止 / 切图 / 失焦立即回静态主图。

use fullfold_core::quiet_gallery::QuietImage;

use crate::bg::AppleFetchOutcome;
use crate::state::apple_live::{
    apple_live_video_key, is_apple_live_video_key, shows_preview_live_control, AppleLiveClick,
    AppleLiveOutcome, AppleLivePhase, AppleLiveReply, APPLE_LIVE_CACHE_DIR,
};
use crate::state::video::StandaloneVideo;
use crate::*;

/// 把后台导出结果转换为状态机结果（不改变状态，只做映射）。
fn live_outcome_from_fetch(result: AppleFetchOutcome) -> AppleLiveOutcome {
    match result {
        AppleFetchOutcome::Ready(path) => AppleLiveOutcome::Ready(path),
        AppleFetchOutcome::CloudOnly => AppleLiveOutcome::CloudOnly,
        AppleFetchOutcome::Canceled => AppleLiveOutcome::Canceled,
        AppleFetchOutcome::TimedOut(message)
        | AppleFetchOutcome::Busy(message)
        | AppleFetchOutcome::Failed(message) => AppleLiveOutcome::Failed(message),
        AppleFetchOutcome::ReadyBytes(_) => {
            AppleLiveOutcome::Failed(crate::i18n::t("原件写入失败").to_string())
        }
    }
}

impl AppView {
    /// 实况伴生视频缓存路径：`<cache>/apple-photos/live/<id_hash>.mov`（可删重建，受 512 MB 预算裁剪）。
    pub(crate) fn apple_live_cache_path(&self, local_id: &str) -> Option<PathBuf> {
        let base = self.apple_cache_base()?;
        let hash = crate::platform::apple_photos::id_hash_hex(local_id);
        Some(
            base.join("apple-photos")
                .join(APPLE_LIVE_CACHE_DIR)
                .join(format!("{hash}.mov")),
        )
    }

    /// 当前预览下标对应的 Apple 实况照片（仅 Quiet 来源、非视频、带 localIdentifier）。
    pub(crate) fn apple_live_preview_image(&self, index: usize) -> Option<QuietImage> {
        if self.preview_source() != PreviewSource::Quiet {
            return None;
        }
        let image = self.quiet.flat.get(index)?;
        shows_preview_live_control(image).then(|| image.clone())
    }

    fn apple_live_current_local_id(&self) -> Option<String> {
        let overlay = self.modal.overlay.as_ref()?;
        if overlay.closing {
            return None;
        }
        self.apple_live_preview_image(overlay.index)
            .map(|image| image.source_id)
    }

    /// 正在原位播放的实况视频键；仅当状态、当前预览资产与缓存文件都吻合时返回。
    pub(crate) fn apple_live_playing_video_key(&self, index: usize) -> Option<String> {
        let image = self.apple_live_preview_image(index)?;
        let live = &self.quiet.apple.live;
        if !live.is_playing_for(&image.source_id) {
            return None;
        }
        live.playing_path().filter(|path| path.is_file())?;
        Some(apple_live_video_key(&image.source_id))
    }

    /// 停止并卸载当前实况原位播放（若独立播放器正挂着实况键）。
    fn stop_apple_live_standalone(&mut self, local_id: Option<&str>) {
        let should_stop = self.video.standalone.as_ref().is_some_and(|video| {
            is_apple_live_video_key(&video.key)
                && local_id.is_none_or(|id| video.key == apple_live_video_key(id))
        });
        if let Some(id) = local_id {
            self.video
                .standalone_resume
                .remove(&apple_live_video_key(id));
        }
        if should_stop {
            self.stop_standalone_playback();
        }
    }

    /// 切图 / 关窗 / 切库 / 取消 Apple 任务：取消在途导出、停止实况播放并清空状态。
    pub(crate) fn reset_apple_live_playback(&mut self) {
        let previous_local_id = self.quiet.apple.live.local_id().map(str::to_string);
        self.quiet.apple.live.reset();
        self.stop_apple_live_standalone(previous_local_id.as_deref());
    }

    /// 窗口失焦 / 静默复核开始：不再继续实况加载或播放（缓存文件保留供下次秒播）。
    pub(crate) fn cancel_apple_live_on_blur(&mut self, cx: &mut Context<Self>) {
        let live = &self.quiet.apple.live;
        let active = matches!(live.phase(), AppleLivePhase::Preparing | AppleLivePhase::Playing);
        let has_standalone = self
            .video
            .standalone
            .as_ref()
            .is_some_and(|video| is_apple_live_video_key(&video.key));
        if active || has_standalone {
            self.reset_apple_live_playback();
            cx.notify();
        }
    }

    /// 点击 Live 图标：加载态 / 播放态点击即停止；其余按缓存与闸门决定秒播或后台导出。
    pub(crate) fn click_apple_live(&mut self, index: usize, cx: &mut Context<Self>) {
        if self
            .modal
            .overlay
            .as_ref()
            .is_none_or(|overlay| overlay.closing)
        {
            return;
        }
        let Some(image) = self.apple_live_preview_image(index) else {
            return;
        };
        let local_id = image.source_id.clone();
        if self.quiet.apple.live.local_id() != Some(local_id.as_str()) {
            self.reset_apple_live_playback();
        }
        let gate_open = self.apple_preview_allowed(&local_id);
        let cached = self
            .apple_live_cache_path(&local_id)
            .filter(|path| path.is_file());
        match self.quiet.apple.live.click(&local_id, cached, gate_open) {
            AppleLiveClick::Blocked => {}
            AppleLiveClick::Stopped => {
                self.stop_apple_live_standalone(Some(&local_id));
                cx.notify();
            }
            AppleLiveClick::PlayCached(path) => {
                self.start_apple_live_playback(&image, &path, cx);
            }
            AppleLiveClick::Export {
                generation,
                cancel,
            } => {
                let Some(dest) = self.apple_live_cache_path(&local_id) else {
                    self.quiet.apple.live.reset();
                    cx.notify();
                    return;
                };
                self.stop_apple_live_standalone(Some(&local_id));
                self.bg.send(Job::ApplePhotosLiveVideo {
                    local_id,
                    dest,
                    generation,
                    cancel,
                });
                cx.notify();
            }
        }
    }

    /// 云端 / 失败提示条上的显式重试：复用同一套点击决策。
    pub(crate) fn retry_apple_live(&mut self, index: usize, cx: &mut Context<Self>) {
        self.click_apple_live(index, cx);
    }

    fn start_apple_live_playback(
        &mut self,
        image: &QuietImage,
        path: &std::path::Path,
        cx: &mut Context<Self>,
    ) {
        if !path.is_file() {
            self.quiet.apple.live.reset();
            cx.notify();
            return;
        }
        let Some(files_root) = path.parent().map(std::path::Path::to_path_buf) else {
            self.quiet.apple.live.reset();
            cx.notify();
            return;
        };
        let key = apple_live_video_key(&image.source_id);
        // 原位播放从适应倍率开始，保证视频舞台矩形与静态主图对齐且不遮住控件。
        self.overlay_reset_fit();
        self.stop_standalone_playback();
        self.video.standalone_resume.remove(&key);
        let mount_id = format!("pv-{}", crate::platform::apple_photos::id_hash_hex(&key));
        self.video.activate_standalone(StandaloneVideo {
            key,
            mount_id,
            video_id: "v0".to_string(),
            title: image.name.clone(),
            file: path.to_path_buf(),
            files_root,
            poster_cover: None,
            autoplay: true,
            resume_sec: None,
            activated_gen: 0,
            width: image.width,
            height: image.height,
        });
        if let Some(video) = self.video.standalone.as_mut() {
            // 实况每次点击都从头重播，不复用普通视频续播进度。
            video.resume_sec = None;
        }
        cx.notify();
    }

    /// 落地后台实况导出结果：闸门关闭 / 已切图 / 关窗只清加载态，绝不卡死转圈。
    pub(crate) fn apply_apple_live_prepared(
        &mut self,
        local_id: String,
        generation: u64,
        result: AppleFetchOutcome,
        cx: &mut Context<Self>,
    ) {
        let allowed = self.apple_requests_allowed()
            && self.apple_live_current_local_id().as_deref() == Some(local_id.as_str());
        if !allowed {
            self.quiet.apple.drop_live_result(&local_id, generation);
            cx.notify();
            return;
        }
        let outcome = live_outcome_from_fetch(result);
        match self
            .quiet
            .apple
            .live
            .apply_result(&local_id, generation, outcome, true)
        {
            AppleLiveReply::Ignored => {}
            AppleLiveReply::Idle | AppleLiveReply::CloudOnly | AppleLiveReply::Failed(_) => {
                cx.notify();
            }
            AppleLiveReply::Playing(path) => {
                if let Some(image) = self
                    .quiet
                    .flat
                    .iter()
                    .find(|image| image.source_id == local_id && shows_preview_live_control(image))
                    .cloned()
                {
                    self.start_apple_live_playback(&image, &path, cx);
                } else {
                    self.quiet.apple.live.reset();
                    cx.notify();
                }
            }
        }
    }

    /// 原生播放器回报 `ended`：卸载视频并切回静态主图（缓存保留，可再次点击重播）。
    pub(crate) fn finish_apple_live_playback(&mut self, local_id: &str, cx: &mut Context<Self>) {
        self.stop_apple_live_standalone(Some(local_id));
        if self.quiet.apple.live.finish_playback(local_id) {
            cx.notify();
        }
    }
}
