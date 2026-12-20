//! iCloud 照片自动补图的可复用核心流程：观察 → 决策 → 派发 → 回包校验 → 受控重试。
//!
//! `app/apple_auto.rs` 只负责把这里返回的取证结果转成真实后台任务/计时器/界面通知；
//! 隔离测试用同一套真实状态与流程接上替身传输，不绕过开关/决策/代次校验直接入队。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use fullfold_core::quiet_gallery::QuietImage;

use super::apple_auto::{
    AppleAutoCardDecision, AppleAutoFailureKind, AppleAutoKey, AppleAutoObserve, AppleAutoScreen,
    AppleAutoState, apple_auto_card_decision_ex,
};
use super::apple_preview::ApplePreviewPhase;
use crate::bg::AppleFetchOutcome;
use crate::platform::apple_photos::{
    ThumbErrorKind, classify_thumb_error, source_local_id, thumb_cache_path, write_cache_file,
};
use crate::ui::quiet_gallery_view::QuietThumbCache;

#[derive(Clone, Debug)]
pub(crate) struct AppleAutoDispatchJob {
    pub(crate) local_id: String,
    pub(crate) px: u32,
    pub(crate) dest: PathBuf,
    pub(crate) generation: u64,
    pub(crate) cancel: Arc<AtomicBool>,
}

#[derive(Clone, Debug)]
pub(crate) struct AppleAutoDeriveFromPreview {
    pub(crate) local_id: String,
    pub(crate) path: PathBuf,
}

#[derive(Clone, Debug)]
pub(crate) struct AppleAutoDeriveFromDisk {
    pub(crate) key: AppleAutoKey,
    pub(crate) thumb_key: (PathBuf, u32),
    pub(crate) flat_ix: usize,
}

#[derive(Default)]
pub(crate) struct AppleAutoPumpOutcome {
    pub(crate) jobs: Vec<AppleAutoDispatchJob>,
    pub(crate) derive_from_preview: Vec<AppleAutoDeriveFromPreview>,
    pub(crate) derive_from_disk: Vec<AppleAutoDeriveFromDisk>,
    pub(crate) next_retry_delay_ms: Option<u64>,
}

pub(crate) struct AppleAutoApplyOutcome {
    pub(crate) applied: Option<(PathBuf, PathBuf)>,
    pub(crate) discarded: bool,
    pub(crate) permanent_failure: bool,
    pub(crate) next_retry_delay_ms: Option<u64>,
}

impl AppleAutoApplyOutcome {
    fn discarded() -> Self {
        Self {
            applied: None,
            discarded: true,
            permanent_failure: false,
            next_retry_delay_ms: None,
        }
    }
}

/// 组合真实 UI 状态的最小流程上下文：所有状态都是正式运行用的同一对象类型。
pub(crate) struct AppleAutoRuntime<'a> {
    pub(crate) now_ms: u64,
    pub(crate) enabled: bool,
    pub(crate) allowed: bool,
    pub(crate) cache_root: Option<&'a Path>,
    pub(crate) root: &'a Path,
    pub(crate) flat: &'a [QuietImage],
    pub(crate) thumbs: &'a mut QuietThumbCache,
    pub(crate) previews: &'a mut HashMap<String, ApplePreviewPhase>,
    pub(crate) auto: &'a mut AppleAutoState,
}

impl<'a> AppleAutoRuntime<'a> {
    fn screen_for_observe(&self, screen: Option<AppleAutoScreen>) -> Option<AppleAutoScreen> {
        if self.enabled && self.allowed {
            screen
        } else {
            None
        }
    }

    pub(crate) fn observe(&mut self, screen: Option<AppleAutoScreen>) -> AppleAutoObserve {
        let screen = self.screen_for_observe(screen);
        self.auto.observe(screen, self.enabled, self.allowed)
    }

    pub(crate) fn after_settle(
        &mut self,
        token: u64,
        current_screen: Option<AppleAutoScreen>,
    ) -> bool {
        let screen = self.screen_for_observe(current_screen);
        self.auto.after_settle(token, screen, self.enabled, self.allowed)
    }

    /// 显式刷新/关闭省流量后的立即观察：仍遵守上下文与空屏边界。
    pub(crate) fn refresh_now(
        &mut self,
        screen: Option<AppleAutoScreen>,
    ) -> AppleAutoPumpOutcome {
        let screen = self.screen_for_observe(screen);
        if !self.auto.force_observe(screen, self.enabled, self.allowed) {
            return AppleAutoPumpOutcome {
                next_retry_delay_ms: self.auto.next_retry_delay_ms(self.now_ms),
                ..Default::default()
            };
        }
        let current = self.auto.screen.clone();
        self.pump(current.as_ref())
    }

    /// 设置 →「相册省流量」显式开关：开启立刻撤任务；关闭清退避并受控重试当前屏。
    pub(crate) fn apply_data_saver_switch(
        &mut self,
        on: bool,
        screen: Option<AppleAutoScreen>,
    ) -> AppleAutoPumpOutcome {
        self.enabled = !on;
        self.auto.cancel_all();
        if on {
            return AppleAutoPumpOutcome::default();
        }
        self.auto.allow_retries_now(self.now_ms);
        self.refresh_now(screen)
    }

    /// 仅对当前屏仍需处理的卡片入队并派发（至多 2 个在途），并返回最近退避等待。
    pub(crate) fn pump(
        &mut self,
        current_screen: Option<&AppleAutoScreen>,
    ) -> AppleAutoPumpOutcome {
        let mut outcome = AppleAutoPumpOutcome::default();
        if !self.enabled || !self.allowed || !self.auto.screen_stable {
            return outcome;
        }
        let Some(screen) = self.auto.screen.clone() else {
            return outcome;
        };
        if current_screen != Some(&screen) {
            self.auto.invalidate_screen();
            return outcome;
        }
        let mut eligible = std::collections::HashSet::new();
        for card in &screen.cards {
            let key = card.key();
            let Some(image) = self.flat.get(card.flat_ix) else {
                self.auto.cancel_asset(&card.local_id);
                continue;
            };
            if !image.is_apple_photo() || image.is_video || image.source_id != card.local_id {
                self.auto.cancel_asset(&card.local_id);
                continue;
            }
            let source = image.thumb_source(self.root);
            let thumb_key = (source, card.px);
            let has_entry = self.thumbs.has_entry(&thumb_key);
            let confirmed_cloud = self.thumbs.cloud(&thumb_key);
            let auto_failed = self.auto.is_failed(&key);
            let failure = self.thumbs.failure_kind(&thumb_key);
            let local_permanent = matches!(failure, Some(ThumbErrorKind::Permanent));
            let local_retryable = matches!(
                failure,
                Some(
                    ThumbErrorKind::Timeout
                        | ThumbErrorKind::Busy
                        | ThumbErrorKind::InvalidData
                        | ThumbErrorKind::Canceled
                )
            );
            let retry_blocked = self.auto.retry_blocked(&key, self.now_ms);
            let phase = self.previews.get(&card.local_id).cloned();
            match apple_auto_card_decision_ex(
                has_entry,
                confirmed_cloud,
                auto_failed,
                local_permanent,
                local_retryable,
                retry_blocked,
                phase.as_ref(),
            ) {
                AppleAutoCardDecision::Enqueue => {
                    eligible.insert(key.clone());
                    self.auto.enqueue_at(&key, self.now_ms);
                }
                AppleAutoCardDecision::DeriveFromPreview => {
                    self.auto.cancel_asset(&card.local_id);
                    if let Some(ApplePreviewPhase::Ready(path)) = phase
                        && path.is_file()
                    {
                        outcome.derive_from_preview.push(AppleAutoDeriveFromPreview {
                            local_id: card.local_id.clone(),
                            path,
                        });
                    }
                }
                AppleAutoCardDecision::Ignore => {
                    self.auto.cancel_asset(&card.local_id);
                }
            }
        }
        self.auto.retain_queue(&eligible);
        let Some(cache_root) = self.cache_root else {
            for dispatch in self.auto.take_dispatch_at(self.now_ms) {
                dispatch.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                self.auto.finish_request(&dispatch.key, dispatch.generation);
            }
            return outcome;
        };
        let dispatches = self.auto.take_dispatch_at(self.now_ms);
        for dispatch in dispatches {
            let key = dispatch.key;
            let Some(card) = screen
                .cards
                .iter()
                .find(|card| card.local_id == key.local_id && card.px == key.px)
            else {
                dispatch.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                self.auto.finish_request(&key, dispatch.generation);
                continue;
            };
            let Some(image) = self.flat.get(card.flat_ix) else {
                dispatch.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                self.auto.finish_request(&key, dispatch.generation);
                continue;
            };
            let source = image.thumb_source(self.root);
            let thumb_key = (source, key.px);
            let dest = thumb_cache_path(cache_root, &key.local_id, key.px);
            if dest.is_file() {
                // 磁盘小图已存在：不联网，交 UI 本地取回/派生。
                dispatch.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                self.auto.finish_request(&key, dispatch.generation);
                outcome.derive_from_disk.push(AppleAutoDeriveFromDisk {
                    key,
                    thumb_key,
                    flat_ix: card.flat_ix,
                });
                continue;
            }
            outcome.jobs.push(AppleAutoDispatchJob {
                local_id: key.local_id,
                px: key.px,
                dest,
                generation: dispatch.generation,
                cancel: dispatch.cancel,
            });
        }
        outcome.next_retry_delay_ms = self.auto.next_retry_delay_ms(self.now_ms);
        outcome
    }

    /// 自动补图回包：所有代次/上下文/当前屏/手动优先校验通过后才允许写缓存。
    pub(crate) fn apply_result(
        &mut self,
        local_id: String,
        px: u32,
        generation: u64,
        result: AppleFetchOutcome,
        current_screen: Option<&AppleAutoScreen>,
    ) -> AppleAutoApplyOutcome {
        let key = AppleAutoKey::new(local_id.clone(), px);
        if !self.auto.finish_request(&key, generation) {
            return AppleAutoApplyOutcome::discarded();
        }
        if !self.enabled || !self.allowed {
            self.auto.cancel_all();
            return AppleAutoApplyOutcome::discarded();
        }
        let Some(screen) = current_screen else {
            self.auto.invalidate_screen();
            return AppleAutoApplyOutcome::discarded();
        };
        if !self.auto.screen_stable || self.auto.screen.as_ref() != Some(screen) {
            self.auto.invalidate_screen();
            return AppleAutoApplyOutcome::discarded();
        }
        let Some(card) = screen
            .cards
            .iter()
            .find(|card| card.local_id == local_id && card.px == px)
            .cloned()
        else {
            self.auto.cancel_asset(&local_id);
            return AppleAutoApplyOutcome::discarded();
        };
        if !matches!(
            self.previews.get(&local_id),
            None | Some(ApplePreviewPhase::Idle)
        ) {
            // 手动请求优先：绝不覆盖其状态或写入旧缓存。
            return AppleAutoApplyOutcome::discarded();
        }
        let Some(image) = self.flat.get(card.flat_ix) else {
            self.auto.cancel_asset(&local_id);
            return AppleAutoApplyOutcome::discarded();
        };
        if !image.is_apple_photo() || image.is_video || image.source_id != local_id {
            return AppleAutoApplyOutcome::discarded();
        }
        let source = image.thumb_source(self.root);
        let thumb_key = (source.clone(), px);
        if self.thumbs.has_entry(&thumb_key) {
            self.auto.mark_success(&key);
            return AppleAutoApplyOutcome {
                applied: None,
                discarded: true,
                permanent_failure: false,
                next_retry_delay_ms: None,
            };
        }
        let now = self.now_ms;
        let mut outcome = AppleAutoApplyOutcome {
            applied: None,
            discarded: false,
            permanent_failure: false,
            next_retry_delay_ms: None,
        };
        match result {
            AppleFetchOutcome::ReadyBytes(bytes) => {
                let Some(cache_root) = self.cache_root else {
                    let delay = self.auto.record_transient_failure(
                        &key,
                        AppleAutoFailureKind::Busy,
                        now,
                    );
                    self.thumbs
                        .mark_retryable_failure(thumb_key, ThumbErrorKind::Busy);
                    outcome.next_retry_delay_ms = self.auto.next_retry_delay_ms(now).or(delay);
                    return outcome;
                };
                let valid = image::load_from_memory(&bytes).ok().is_some_and(|decoded| {
                    let w = decoded.width();
                    let h = decoded.height();
                    w > 0 && h > 0 && w.max(h) <= 8192
                });
                if !valid {
                    let delay = self.auto.record_transient_failure(
                        &key,
                        AppleAutoFailureKind::InvalidData,
                        now,
                    );
                    self.thumbs
                        .mark_retryable_failure(thumb_key, ThumbErrorKind::InvalidData);
                    outcome.next_retry_delay_ms = self.auto.next_retry_delay_ms(now).or(delay);
                    return outcome;
                }
                let dest = thumb_cache_path(cache_root, &local_id, px);
                match write_cache_file(&dest, &bytes) {
                    Ok(()) => {
                        self.thumbs.insert(thumb_key, dest.clone());
                        self.auto.mark_success(&key);
                        outcome.applied = Some((source, dest));
                    }
                    Err(_) => {
                        let delay = self.auto.record_transient_failure(
                            &key,
                            AppleAutoFailureKind::Busy,
                            now,
                        );
                        self.thumbs
                            .mark_retryable_failure(thumb_key, ThumbErrorKind::Busy);
                        outcome.next_retry_delay_ms = self.auto.next_retry_delay_ms(now).or(delay);
                    }
                }
            }
            AppleFetchOutcome::Ready(path) => {
                // 兼容旧回包形式（新后台任务返回 ReadyBytes，在 UI 校验后才写盘）。
                if path.is_file() {
                    self.thumbs.insert(thumb_key, path.clone());
                    self.auto.mark_success(&key);
                    outcome.applied = Some((source, path));
                } else {
                    self.auto.mark_failed(key);
                    self.thumbs.mark_failed(thumb_key);
                    outcome.permanent_failure = true;
                }
            }
            AppleFetchOutcome::CloudOnly => {
                self.auto.mark_failed(key);
                self.thumbs.mark_cloud(thumb_key);
                outcome.permanent_failure = true;
            }
            AppleFetchOutcome::Canceled => {
                let delay =
                    self.auto
                        .record_transient_failure(&key, AppleAutoFailureKind::Canceled, now);
                self.thumbs.mark_canceled(thumb_key);
                outcome.next_retry_delay_ms = self.auto.next_retry_delay_ms(now).or(delay);
            }
            AppleFetchOutcome::TimedOut(_) => {
                let delay =
                    self.auto
                        .record_transient_failure(&key, AppleAutoFailureKind::Timeout, now);
                self.thumbs
                    .mark_retryable_failure(thumb_key, ThumbErrorKind::Timeout);
                outcome.next_retry_delay_ms = self.auto.next_retry_delay_ms(now).or(delay);
            }
            AppleFetchOutcome::Busy(_) => {
                let delay = self.auto.record_transient_failure(
                    &key,
                    AppleAutoFailureKind::Busy,
                    now,
                );
                self.thumbs
                    .mark_retryable_failure(thumb_key, ThumbErrorKind::Busy);
                outcome.next_retry_delay_ms = self.auto.next_retry_delay_ms(now).or(delay);
            }
            AppleFetchOutcome::Failed(_) => {
                self.auto.mark_failed(key);
                self.thumbs.mark_failed(thumb_key);
                outcome.permanent_failure = true;
            }
        }
        outcome
    }
}

/// 自动补图上下文准入的纯决策（正式 AppView 与隔离测试共用同一判定）。
#[derive(Clone, Copy, Debug)]
pub(crate) struct AppleAutoContext {
    pub(crate) data_saver: bool,
    pub(crate) cache_pending: bool,
    pub(crate) settings_open: bool,
    pub(crate) modal_blocked: bool,
    pub(crate) search_overlay: bool,
    pub(crate) gallery_active: bool,
    pub(crate) apple_active: bool,
    pub(crate) phase_ready: bool,
    pub(crate) permission_can_read: bool,
    /// 严格活动核验闸门：前台激活、当前代际已核验、权限可读且不在复核在途。
    pub(crate) live_verified: bool,
}

pub(crate) fn apple_auto_context_allowed(ctx: &AppleAutoContext) -> bool {
    !ctx.data_saver
        && !ctx.cache_pending
        && !ctx.settings_open
        && !ctx.modal_blocked
        && !ctx.search_overlay
        && ctx.gallery_active
        && ctx.apple_active
        && ctx.phase_ready
        && ctx.permission_can_read
        && ctx.live_verified
}

/// 把本地 Apple 缩略图的错误哨兵落到独立状态：云端/永久/可恢复分开，不互相冒充。
/// 返回可恢复失败需等待的退避毫秒（非 Apple 或云端/永久返回 None）。
pub(crate) fn apply_local_apple_thumb_error(
    thumbs: &mut QuietThumbCache,
    auto: &mut AppleAutoState,
    source: &Path,
    px: u32,
    message: &str,
    now_ms: u64,
) -> Option<u64> {
    if source_local_id(source).is_none() {
        return None;
    }
    let key = (source.to_path_buf(), px);
    match classify_thumb_error(message) {
        ThumbErrorKind::CloudOnly => {
            thumbs.mark_cloud(key);
            None
        }
        ThumbErrorKind::Canceled => {
            thumbs.mark_canceled(key);
            note_local_apple_failure(auto, source, px, AppleAutoFailureKind::Canceled, now_ms)
        }
        ThumbErrorKind::Timeout => {
            thumbs.mark_retryable_failure(key, ThumbErrorKind::Timeout);
            note_local_apple_failure(auto, source, px, AppleAutoFailureKind::Timeout, now_ms)
        }
        ThumbErrorKind::Busy => {
            thumbs.mark_retryable_failure(key, ThumbErrorKind::Busy);
            note_local_apple_failure(auto, source, px, AppleAutoFailureKind::Busy, now_ms)
        }
        ThumbErrorKind::InvalidData => {
            thumbs.mark_retryable_failure(key, ThumbErrorKind::InvalidData);
            note_local_apple_failure(auto, source, px, AppleAutoFailureKind::InvalidData, now_ms)
        }
        ThumbErrorKind::Permanent => {
            thumbs.mark_failed(key);
            None
        }
    }
}

/// 本地缩略图返回超时/拥塞/取消后，登记到自动补图的独立可恢复状态。
pub(crate) fn note_local_apple_failure(
    auto: &mut AppleAutoState,
    source: &Path,
    px: u32,
    kind: AppleAutoFailureKind,
    now_ms: u64,
) -> Option<u64> {
    let local_id = source_local_id(source)?;
    let key = AppleAutoKey::new(local_id, px);
    auto.record_local_failure(&key, kind, now_ms)
}

#[cfg(test)]
#[path = "../../tests/unit/apple_auto_flow_tests.rs"]
mod flow_tests;
