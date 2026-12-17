//! Apple / iCloud 照片当前屏自动补图：主窗口侧的真实观察、停滚计时、任务派发与回包落地。
//!
//! 纯几何与有界队列在 `state/apple_auto.rs`；这里只负责在已确认授权、当前屏与
//! 请求代次都仍有效时联网拉取目标尺寸小图，并给手动云朵 / 预览 / 切库 / 撤权让路。

use std::collections::HashSet;

use crate::bg::AppleFetchOutcome;
#[cfg(not(target_family = "wasm"))]
use crate::bg::Job;
use crate::state::apple_auto::{
    apple_auto_card_decision, apple_visible_cards, AppleAutoCardDecision, AppleAutoKey,
    AppleAutoObserve, AppleAutoScreen, APPLE_AUTO_SETTLE_DELAY,
};
use crate::state::quiet::ApplePreviewPhase;
use crate::ui::quiet_gallery_view::QuietGalleryPhase;
use crate::*;

impl AppView {
    /// 取消全部自动补图队列、在途任务并推进其独立代次（不影响手动预览 / 视频请求）。
    pub(crate) fn cancel_apple_auto_requests(&mut self) {
        self.quiet.apple.cancel_auto_requests();
    }

    /// 设置 → 高级「相册省流量」：写入设置并立即生效。
    ///
    /// 开启会立刻撤销自动队列与在途任务，停止浏览时自动补图；点云朵、主动打开大图
    /// 或重试仍走既有单张按需路径，只影响当前一张。关闭时等当前屏下一次观察重新停滚计时后恢复自动补图。
    pub(crate) fn set_apple_photos_data_saver(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.settings.apple_photos_data_saver == on {
            return;
        }
        self.settings.apple_photos_data_saver = on;
        self.cancel_apple_auto_requests();
        self.save_preferences();
        self.show_notice(if on {
            crate::i18n::t("已开启相册省流量，已停止浏览时自动补图；点云朵、主动打开大图或重试只加载当前一张").into()
        } else {
            crate::i18n::t("已关闭相册省流量，将自动加载当前屏的 iCloud 缩略图").into()
        });
        cx.notify();
    }

    /// 自动补图允许运行的真实上下文：未开省流量、仍在 Apple 图库网格、覆盖当前前台代际
    /// 且权限已确认可读、内容已通过核验；弹窗 / 快看 / 详情打开时暂停自动补图。
    fn apple_auto_context_allowed(&self) -> bool {
        !self.settings.apple_photos_data_saver
            && self.modal.overlay.is_none()
            && self.quiet_gallery_active()
            && self.is_apple_repo_active()
            && matches!(self.quiet.phase, QuietGalleryPhase::Ready(_))
            && self.quiet.apple.permission.can_read()
            && !self.apple_content_unverified()
    }

    /// 用与虚拟列表相同的排版几何算出当前窗口真实相交的 Apple 静态卡片快照。
    fn apple_auto_current_screen(&self) -> AppleAutoScreen {
        let mode = self.quiet.layout_key.0;
        let row_card_h = match mode {
            1 => crate::ui::quiet_gallery_view::quiet_row_tile_h(self.navigation.tile_scale),
            2 => crate::ui::quiet_gallery_view::QUIET_LIST_ROW_H,
            _ => 0.0,
        };
        let scroll_top = self.quiet.scroll_top();
        let scroll_top = if scroll_top.is_finite() && scroll_top > 0.0 {
            scroll_top
        } else {
            0.0
        };
        let viewport_h = self.quiet.scroll.bounds().size.height.as_f32();
        let viewport_h = if viewport_h.is_finite() && viewport_h > 0.0 {
            viewport_h
        } else {
            0.0
        };
        let cards = apple_visible_cards(
            self.quiet.flat.as_slice(),
            self.quiet.layout_key,
            self.quiet.bands.as_slice(),
            self.quiet.rows.as_slice(),
            self.quiet.sizes.as_slice(),
            row_card_h,
            scroll_top,
            viewport_h,
        );
        AppleAutoScreen {
            layout_key: self.quiet.layout_key,
            scroll_top_bits: scroll_top.to_bits(),
            viewport_h_bits: viewport_h.to_bits(),
            cards,
        }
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
        match self.quiet.apple.auto.observe(screen, enabled, allowed) {
            AppleAutoObserve::ArmTimer { token } => {
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(APPLE_AUTO_SETTLE_DELAY)
                        .await;
                    let _ = this.update(cx, |this, _cx| {
                        this.apple_auto_after_settle(token);
                    });
                })
                .detach();
            }
            AppleAutoObserve::Stable => self.apple_auto_pump(),
            AppleAutoObserve::Waiting | AppleAutoObserve::Idle => {}
        }
    }

    /// 停滚计时到期：再次核对真实布局与滚动状态未变后才允许自动派发。
    pub(crate) fn apple_auto_after_settle(&mut self, token: u64) {
        let enabled = !self.settings.apple_photos_data_saver;
        let allowed = self.apple_auto_context_allowed();
        let current = if enabled && allowed {
            Some(self.apple_auto_current_screen())
        } else {
            None
        };
        if self
            .quiet
            .apple
            .auto
            .after_settle(token, current, enabled, allowed)
        {
            self.apple_auto_pump();
        }
    }

    /// 仅对当前屏、已确认云端、仍满足自动条件的卡片入队并派发，最多 2 个在途。
    pub(crate) fn apple_auto_pump(&mut self) {
        if !self.apple_auto_context_allowed() || !self.quiet.apple.auto.screen_stable {
            return;
        }
        let Some(screen) = self.quiet.apple.auto.screen.clone() else {
            return;
        };
        let current = self.apple_auto_current_screen();
        if current != screen {
            // 定时器 / 渲染之间屏或布局已变：不按旧屏派发，等下一次观察重新计时。
            self.quiet.apple.auto.invalidate_screen();
            return;
        }
        let Some(root) = self.quiet.root.clone() else {
            return;
        };
        let visible_cards = screen.cards;
        let mut eligible: HashSet<AppleAutoKey> = HashSet::new();
        for card in &visible_cards {
            let key = card.key();
            let Some(image) = self.quiet.flat.get(card.flat_ix) else {
                self.quiet.apple.auto.cancel_asset(&card.local_id);
                continue;
            };
            if !image.is_apple_photo() || image.is_video || image.source_id != card.local_id {
                self.quiet.apple.auto.cancel_asset(&card.local_id);
                continue;
            }
            let source = image.thumb_source(&root);
            let thumb_key = (source, card.px);
            let has_entry = self.quiet.thumbs.has_entry(&thumb_key);
            let confirmed_cloud = self.quiet.thumbs.cloud(&thumb_key);
            let auto_failed = self.quiet.apple.auto.is_failed(&key);
            let phase = self.quiet.apple.previews.get(&card.local_id).cloned();
            match apple_auto_card_decision(
                has_entry,
                confirmed_cloud,
                auto_failed,
                phase.as_ref(),
            ) {
                AppleAutoCardDecision::Enqueue => {
                    eligible.insert(key.clone());
                    self.quiet.apple.auto.enqueue(&key);
                }
                AppleAutoCardDecision::DeriveFromPreview => {
                    self.quiet.apple.auto.cancel_asset(&card.local_id);
                    if let Some(ApplePreviewPhase::Ready(path)) = phase
                        && path.is_file()
                    {
                        self.backfill_apple_small_thumbs_auto(&card.local_id, &path);
                    }
                }
                AppleAutoCardDecision::Ignore => {
                    // 本地命中 / 已失败 / 未确认云端 / 手动请求在场：给手动让路并撤销自动任务。
                    self.quiet.apple.auto.cancel_asset(&card.local_id);
                }
            }
        }
        self.quiet.apple.auto.retain_queue(&eligible);
        #[cfg(not(target_family = "wasm"))]
        {
            let dispatches = self.quiet.apple.auto.take_dispatch();
            let Some(cache_base) = self.apple_cache_base() else {
                return;
            };
            for dispatch in dispatches {
                let key = dispatch.key;
                let Some(card) = visible_cards
                    .iter()
                    .find(|card| card.local_id == key.local_id && card.px == key.px)
                else {
                    dispatch.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    self.quiet.apple.auto.finish_request(&key, dispatch.generation);
                    continue;
                };
                let Some(image) = self.quiet.flat.get(card.flat_ix) else {
                    dispatch.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    self.quiet.apple.auto.finish_request(&key, dispatch.generation);
                    continue;
                };
                let source = image.thumb_source(&root);
                let thumb_key = (source, key.px);
                let has_entry = self.quiet.thumbs.has_entry(&thumb_key);
                let confirmed_cloud = self.quiet.thumbs.cloud(&thumb_key);
                let auto_failed = self.quiet.apple.auto.is_failed(&key);
                let phase = self.quiet.apple.previews.get(&key.local_id).cloned();
                if apple_auto_card_decision(
                    has_entry,
                    confirmed_cloud,
                    auto_failed,
                    phase.as_ref(),
                ) != AppleAutoCardDecision::Enqueue
                {
                    dispatch.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    self.quiet.apple.auto.finish_request(&key, dispatch.generation);
                    continue;
                }
                let dest = crate::bg::apple_thumb::thumb_path(&cache_base, &key.local_id, key.px);
                if dest.is_file() {
                    // 磁盘小图已存在：不联网，走本地取回 / 派生。
                    dispatch.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                    self.quiet.apple.auto.finish_request(&key, dispatch.generation);
                    self.quiet
                        .thumbs
                        .request_derived_thumb_auto(&thumb_key, card.flat_ix, &self.bg);
                    continue;
                }
                self.bg.send(Job::ApplePhotosAutoThumb {
                    local_id: key.local_id,
                    px: key.px,
                    dest,
                    generation: dispatch.generation,
                    cancel: dispatch.cancel,
                });
            }
        }
        #[cfg(target_family = "wasm")]
        {
            // 网页演示没有 PhotoKit 与本地缩略图缓存：不取派发、不发送相册加载任务，
            // 清掉本次入队状态，确保浏览器演示绝不触发真实相册请求。
            self.cancel_apple_auto_requests();
        }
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
        let key = AppleAutoKey::new(local_id.clone(), px);
        if !self.quiet.apple.auto.finish_request(&key, generation) {
            return;
        }
        if !self.apple_auto_context_allowed() {
            self.cancel_apple_auto_requests();
            return;
        }
        let current = self.apple_auto_current_screen();
        let expected = self.quiet.apple.auto.screen.clone();
        if !self.quiet.apple.auto.screen_stable || expected.as_ref() != Some(&current) {
            self.quiet.apple.auto.invalidate_screen();
            return;
        }
        let Some(card) = current
            .cards
            .iter()
            .find(|card| card.local_id == local_id && card.px == px)
            .cloned()
        else {
            self.quiet.apple.auto.cancel_asset(&local_id);
            return;
        };
        if !matches!(
            self.quiet.apple.previews.get(&local_id),
            None | Some(ApplePreviewPhase::Idle)
        ) {
            // 手动请求已出现：让手动路径主导，不覆盖其状态/缓存。
            return;
        }
        let Some(image) = self.quiet.flat.get(card.flat_ix).cloned() else {
            self.quiet.apple.auto.cancel_asset(&local_id);
            return;
        };
        if !image.is_apple_photo() || image.is_video || image.source_id != local_id {
            return;
        }
        let Some(root) = self.quiet.root.clone() else {
            return;
        };
        let source = image.thumb_source(&root);
        let thumb_key = (source.clone(), px);
        match result {
            AppleFetchOutcome::Ready(path) => {
                if path.is_file() {
                    self.interaction
                        .compare_drag_preview
                        .apply_thumbnail(&source, &path);
                    self.quiet.thumbs.insert(thumb_key, path);
                } else {
                    self.quiet.apple.auto.mark_failed(key);
                    self.quiet.thumbs.mark_failed(thumb_key);
                }
            }
            AppleFetchOutcome::CloudOnly => {
                self.quiet.apple.auto.mark_failed(key);
                self.quiet.thumbs.mark_cloud(thumb_key);
            }
            AppleFetchOutcome::Canceled => {
                self.quiet.apple.auto.mark_failed(key);
                self.quiet.thumbs.mark_canceled(thumb_key);
            }
            AppleFetchOutcome::Failed(_) => {
                self.quiet.apple.auto.mark_failed(key);
                self.quiet.thumbs.mark_failed(thumb_key);
            }
        }
        self.sync_compare_quiet_thumb(&source, cx);
        self.apple_auto_pump();
        cx.notify();
    }
}
