//! iCloud 照片当前屏自动补图：主窗口侧的真实观察、停滚计时、任务派发与回包落地。
//!
//! 纯几何、可恢复失败状态与校验流程在 `state/apple_auto.rs` / `state/apple_auto_flow.rs`；
//! 这里只把流程结果转成后台任务、计时器与界面通知，并在落盘前用真实上下文复核。

use crate::bg::AppleFetchOutcome;
#[cfg(not(target_family = "wasm"))]
use crate::bg::Job;
use crate::state::apple_auto::{
    AppleAutoObserve, AppleAutoScreen, APPLE_AUTO_SETTLE_DELAY,
    apple_auto_screen_layout_key, apple_visible_cards_for_timeline,
};
use crate::state::apple_auto_flow::{
    AppleAutoApplyOutcome, AppleAutoContext, AppleAutoPumpOutcome, AppleAutoRuntime,
    apple_auto_context_allowed as apple_auto_context_allowed_pure, note_local_apple_failure,
};
use crate::state::quiet::ApplePhotosState;
use crate::ui::quiet_gallery_view::QuietGalleryPhase;
use crate::*;

impl AppView {
    pub(crate) fn apple_auto_now_ms(&self) -> u64 {
        self.boot.elapsed().as_millis() as u64
    }

    /// 取消全部自动补图队列、在途任务并推进其独立代次（不影响手动预览 / 视频请求）。
    pub(crate) fn cancel_apple_auto_requests(&mut self) {
        self.quiet.apple.cancel_auto_requests();
        self.quiet.apple.cancel_album_request();
    }

    /// 退出前统一停掉后台自动任务（自动补图队列与云同步定时检查）。
    pub(crate) fn prepare_app_quit(&mut self, _cx: &mut Context<Self>) {
        self.cancel_apple_auto_requests();
        #[cfg(not(target_family = "wasm"))]
        self.cloud_sync_prepare_exit();
    }

    /// 用当前真实 UI 状态构造自动补图流程上下文；只在闭包执行期间借用相关状态。
    fn apple_auto_run<R>(&mut self, f: impl FnOnce(&mut AppleAutoRuntime<'_>) -> R) -> R {
        let root = self.quiet.root.clone().unwrap_or_else(|| PathBuf::from("/"));
        let flat = self.quiet.flat.clone();
        let cache_base = self.apple_cache_base();
        let now_ms = self.apple_auto_now_ms();
        let enabled = !self.settings.apple_photos_data_saver;
        let allowed = self.apple_auto_context_allowed();
        let quiet = &mut self.quiet;
        let ApplePhotosState { previews, auto, .. } = &mut quiet.apple;
        let mut runtime = AppleAutoRuntime {
            now_ms,
            enabled,
            allowed,
            cache_root: cache_base.as_deref(),
            root: &root,
            flat: flat.as_slice(),
            thumbs: &mut quiet.thumbs,
            previews,
            auto,
        };
        f(&mut runtime)
    }

    /// 设置 → 高级「相册省流量」：写入设置并立即生效。
    ///
    /// 开启立刻撤销自动队列与在途任务；关闭时清理可恢复退避并立即按真实时间线视口
    /// 受控重试当前屏（含已确认云端与本地超时/拥塞/取消项），仍不冒充云端、不碰原图。
    pub(crate) fn set_apple_photos_data_saver(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.settings.apple_photos_data_saver == on {
            return;
        }
        self.settings.apple_photos_data_saver = on;
        self.save_preferences();
        let enabled = !on;
        let allowed = self.apple_auto_context_allowed();
        let screen = if enabled
            && allowed
            && self.quiet.apple.timeline.has_layout()
            && self.quiet.apple.timeline_scroll.bounds().size.height.as_f32() > 0.0
        {
            Some(self.apple_auto_current_screen())
        } else {
            None
        };
        let outcome = self.apple_auto_run(|runtime| runtime.apply_data_saver_switch(on, screen));
        self.apple_auto_apply_pump_outcome(outcome, cx);
        self.show_notice(if on {
            crate::i18n::t("已开启相册省流量，已停止浏览时自动补图；点云朵、主动打开大图或重试只加载当前一张").into()
        } else {
            crate::i18n::t("已关闭相册省流量，将自动加载当前屏的 iCloud 缩略图").into()
        });
        cx.notify();
    }

    /// 自动补图允许运行的真实上下文：未开省流量、无设置/弹窗/快看/详情遮挡、
    /// 仍在 Apple 图库网格、覆盖当前前台代际且权限已确认可读、严格活动核验通过。
    fn apple_auto_context_allowed(&self) -> bool {
        apple_auto_context_allowed_pure(&AppleAutoContext {
            data_saver: self.settings.apple_photos_data_saver,
            settings_open: self.window_controls.settings_tab.is_some(),
            modal_blocked: self.shortcut_modal_blocks_focus(),
            search_overlay: self.navigation.search_panel.is_some()
                || self.navigation.popup.is_some()
                || self.navigation.context_menu.is_some(),
            gallery_active: self.quiet_gallery_active(),
            apple_active: self.is_apple_repo_active(),
            phase_ready: matches!(self.quiet.phase, QuietGalleryPhase::Ready(_)),
            permission_can_read: self.quiet.apple.permission.can_read(),
            live_verified: self.apple_requests_allowed(),
        })
    }

    /// 用 iCloud 时间线虚拟行模型的真实几何算出当前窗口相交的 Apple 静态卡片快照。
    fn apple_auto_current_screen(&self) -> AppleAutoScreen {
        let scroll_top = self.apple_timeline_scroll_top();
        let scroll_top = if scroll_top.is_finite() && scroll_top > 0.0 {
            scroll_top
        } else {
            0.0
        };
        let viewport_h = self.quiet.apple.timeline_scroll.bounds().size.height.as_f32();
        let viewport_h = if viewport_h.is_finite() && viewport_h > 0.0 {
            viewport_h
        } else {
            0.0
        };
        let Some(layout) = self.quiet.apple.timeline.layout() else {
            return AppleAutoScreen {
                layout_key: (0, 0, 0, 0),
                scroll_top_bits: scroll_top.to_bits(),
                viewport_h_bits: viewport_h.to_bits(),
                cards: Vec::new(),
            };
        };
        let layout_key = apple_auto_screen_layout_key(
            &layout,
            self.quiet.apple.timeline.layout_builds,
            self.quiet.apple.date_mode.index(),
            self.quiet.apple.layout_mode,
        );
        let cards = apple_visible_cards_for_timeline(
            self.quiet.flat.as_slice(),
            &layout,
            scroll_top,
            viewport_h,
        );
        AppleAutoScreen {
            layout_key,
            scroll_top_bits: scroll_top.to_bits(),
            viewport_h_bits: viewport_h.to_bits(),
            cards,
        }
    }

    /// 从已渲染的可见命中构造自动补图屏快照，避免同帧重复算可见几何。
    fn apple_auto_screen_from_hits(
        &self,
        layout: &crate::ui::quiet_gallery_view::AppleTimelineLayout,
        layout_builds: u64,
        visible: &[crate::ui::quiet_gallery_view::apple_timeline::AppleVisibleHit],
    ) -> AppleAutoScreen {
        let scroll_top = self.apple_timeline_scroll_top();
        let scroll_top = if scroll_top.is_finite() && scroll_top > 0.0 {
            scroll_top
        } else {
            0.0
        };
        let viewport_h = self.quiet.apple.timeline_scroll.bounds().size.height.as_f32();
        let viewport_h = if viewport_h.is_finite() && viewport_h > 0.0 {
            viewport_h
        } else {
            0.0
        };
        let flat = self.quiet.flat.as_slice();
        let cards = visible
            .iter()
            .filter_map(|hit| {
                let image = flat.get(hit.flat_ix)?;
                (image.is_apple_photo() && !image.is_video).then(|| {
                    crate::state::apple_auto::AppleVisibleCard {
                        flat_ix: hit.flat_ix,
                        local_id: image.source_id.clone(),
                        px: hit.px,
                    }
                })
            })
            .collect();
        AppleAutoScreen {
            layout_key: apple_auto_screen_layout_key(
                layout,
                layout_builds,
                self.quiet.apple.date_mode.index(),
                self.quiet.apple.layout_mode,
            ),
            scroll_top_bits: scroll_top.to_bits(),
            viewport_h_bits: viewport_h.to_bits(),
            cards,
        }
    }

    fn apple_auto_apply_pump_outcome(
        &mut self,
        outcome: AppleAutoPumpOutcome,
        cx: &mut Context<Self>,
    ) {
        for derive in outcome.derive_from_preview {
            self.backfill_apple_small_thumbs_auto(&derive.local_id, &derive.path);
        }
        for derive in outcome.derive_from_disk {
            self.quiet
                .thumbs
                .request_derived_thumb_auto(&derive.thumb_key, derive.flat_ix, &self.bg);
            let _ = derive.key;
        }
        #[cfg(not(target_family = "wasm"))]
        for job in outcome.jobs {
            self.bg.send(Job::ApplePhotosAutoThumb {
                local_id: job.local_id,
                px: job.px,
                generation: job.generation,
                cancel: job.cancel,
            });
        }
        #[cfg(target_family = "wasm")]
        for job in outcome.jobs {
            job.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            let key = crate::state::apple_auto::AppleAutoKey::new(job.local_id, job.px);
            self.quiet.apple.auto.finish_request(&key, job.generation);
        }
        if let Some(delay) = outcome.next_retry_delay_ms {
            self.apple_auto_schedule_retry(delay, cx);
        }
    }

    pub(crate) fn apple_auto_schedule_retry(&mut self, delay_ms: u64, cx: &mut Context<Self>) {
        if delay_ms == 0 || self.settings.apple_photos_data_saver {
            return;
        }
        let now = self.apple_auto_now_ms();
        let due = now.saturating_add(delay_ms);
        if self.quiet.apple.auto_retry_armed_until_ms > now
            && self.quiet.apple.auto_retry_armed_until_ms <= due
        {
            return;
        }
        self.quiet.apple.auto_retry_armed_until_ms = due;
        self.quiet.apple.auto_retry_token = self.quiet.apple.auto_retry_token.wrapping_add(1);
        let token = self.quiet.apple.auto_retry_token;
        let wait_ms = delay_ms.saturating_add(16);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(wait_ms))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.quiet.apple.auto_retry_token != token {
                    return;
                }
                this.quiet.apple.auto_retry_armed_until_ms = 0;
                if let Some(delay) = this.apple_auto_pump(cx)
                    && delay > 0
                {
                    this.apple_auto_schedule_retry(delay, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 立即按当前时间线视口重新观察当前屏（关闭省流量 / 显式刷新）；仍受上下文边界约束。
    pub(crate) fn apple_auto_refresh_now(&mut self, cx: &mut Context<Self>) {
        let enabled = !self.settings.apple_photos_data_saver;
        let allowed = self.apple_auto_context_allowed();
        let viewport_ready = self
            .quiet
            .apple
            .timeline_scroll
            .bounds()
            .size
            .height
            .as_f32()
            > 0.0;
        let screen = if enabled && allowed && self.quiet.apple.timeline.has_layout() && viewport_ready {
            Some(self.apple_auto_current_screen())
        } else {
            None
        };
        let outcome = self.apple_auto_run(|runtime| runtime.refresh_now(screen));
        self.apple_auto_apply_pump_outcome(outcome, cx);
        cx.notify();
    }

    /// 由 `gallery.rs` 既有可视回调每帧调用：观察真实屏幕、更新停滚计时或泵队列。
    pub(crate) fn apple_auto_observe_screen(&mut self, cx: &mut Context<Self>) {
        let enabled = !self.settings.apple_photos_data_saver;
        let allowed = self.apple_auto_context_allowed();
        let screen = if enabled && allowed {
            Some(self.apple_auto_current_screen())
        } else {
            None
        };
        let observe = self.apple_auto_run(|runtime| runtime.observe(screen));
        self.apple_auto_after_observe(observe, cx);
    }

    fn apple_auto_after_observe(&mut self, observe: AppleAutoObserve, cx: &mut Context<Self>) {
        match observe {
            AppleAutoObserve::ArmTimer { token } => {
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(APPLE_AUTO_SETTLE_DELAY)
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.apple_auto_after_settle(token, cx);
                    });
                })
                .detach();
            }
            AppleAutoObserve::Stable => {
                self.apple_auto_pump(cx);
            }
            AppleAutoObserve::Waiting | AppleAutoObserve::Idle => {}
        }
    }

    /// 由时间线行回调传入同帧已算好的可见命中，避免观察阶段重复计算几何。
    pub(crate) fn apple_auto_observe_timeline_visible(
        &mut self,
        layout: &crate::ui::quiet_gallery_view::AppleTimelineLayout,
        layout_builds: u64,
        visible: &[crate::ui::quiet_gallery_view::apple_timeline::AppleVisibleHit],
        cx: &mut Context<Self>,
    ) {
        let enabled = !self.settings.apple_photos_data_saver;
        let allowed = self.apple_auto_context_allowed();
        let screen = if enabled && allowed {
            Some(self.apple_auto_screen_from_hits(layout, layout_builds, visible))
        } else {
            None
        };
        let observe = self.apple_auto_run(|runtime| runtime.observe(screen));
        self.apple_auto_after_observe(observe, cx);
    }

    /// 停滚计时到期：再次核对真实布局与滚动状态未变后才允许自动派发。
    pub(crate) fn apple_auto_after_settle(&mut self, token: u64, cx: &mut Context<Self>) {
        let enabled = !self.settings.apple_photos_data_saver;
        let allowed = self.apple_auto_context_allowed();
        let current = if enabled && allowed {
            Some(self.apple_auto_current_screen())
        } else {
            None
        };
        let ok = self.apple_auto_run(|runtime| runtime.after_settle(token, current));
        if ok {
            self.apple_auto_pump(cx);
        }
    }

    /// 仅对当前屏、已确认云端或本地可恢复失败、仍满足自动条件的卡片入队并派发，最多 2 个在途。
    pub(crate) fn apple_auto_pump(&mut self, cx: &mut Context<Self>) -> Option<u64> {
        #[cfg(target_family = "wasm")]
        {
            self.cancel_apple_auto_requests();
            let _ = cx;
            return None;
        }
        #[cfg(not(target_family = "wasm"))]
        {
            if !self.apple_auto_context_allowed() || !self.quiet.apple.auto.screen_stable {
                return None;
            }
            let current = self.apple_auto_current_screen();
            let outcome = self.apple_auto_run(|runtime| runtime.pump(Some(&current)));
            let delay = outcome.next_retry_delay_ms;
            self.apple_auto_apply_pump_outcome(outcome, cx);
            delay
        }
    }

    /// 本地缩略图超时 / 拥塞 / 取消后登记独立可重试状态；返回建议退避毫秒。
    pub(crate) fn apple_auto_note_local_failure(
        &mut self,
        source: &std::path::Path,
        px: u32,
        kind: crate::state::apple_auto::AppleAutoFailureKind,
    ) -> Option<u64> {
        let now_ms = self.apple_auto_now_ms();
        note_local_apple_failure(&mut self.quiet.apple.auto, source, px, kind, now_ms)
    }

    /// 当前屏自动派生小图：只补未尝试尺寸；尊重已有成功、在途、失败与取消终态。
    /// 云端占位说明本地原始缩略图不可取，允许由已落盘的本地高清预览转为一次派生；
    /// 其随后失败会命中失败终态，不会随渲染循环。
    pub(crate) fn backfill_apple_small_thumbs_auto(
        &mut self,
        local_id: &str,
        preview_path: &std::path::Path,
    ) -> bool {
        if !self.apple_preview_allowed(local_id)
            || self.apple_preview_cache_path(local_id).as_deref() != Some(preview_path)
            || !preview_path.is_file()
        {
            return false;
        }
        let source = std::path::PathBuf::from(format!(
            "{}{}",
            fullfold_core::quiet_gallery::APPLE_PHOTO_SOURCE_PREFIX,
            local_id
        ));
        let mut changed = false;
        for px in [128u32, 256, 512] {
            changed |= self.quiet.thumbs.request_derived_thumb_auto(
                &(source.clone(), px),
                crate::ui::quiet_gallery_view::QUIET_THUMB_PINNED,
                &self.bg,
            );
        }
        changed
    }

    /// 自动补图回包落地：代次、授权上下文、当前屏与手动优先任一不符都静默丢弃且不写缓存。
    pub(crate) fn apply_apple_auto_thumb_result(
        &mut self,
        local_id: String,
        px: u32,
        generation: u64,
        result: AppleFetchOutcome,
        cx: &mut Context<Self>,
    ) {
        let current = self.apple_auto_current_screen();
        let outcome: AppleAutoApplyOutcome = self.apple_auto_run(|runtime| {
            runtime.apply_result(local_id, px, generation, result, Some(&current))
        });
        if let Some((source, path)) = outcome.applied {
            self.interaction
                .compare_drag_preview
                .apply_thumbnail(&source, &path);
            self.sync_compare_quiet_thumb(&source, cx);
        }
        if let Some(delay) = outcome.next_retry_delay_ms {
            self.apple_auto_schedule_retry(delay, cx);
        }
        if outcome.discarded {
            return;
        }
        if let Some(delay) = self.apple_auto_pump(cx)
            && delay > 0
        {
            self.apple_auto_schedule_retry(delay, cx);
        }
        cx.notify();
    }
}
