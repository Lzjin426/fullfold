//! iCloud 照片窗口激活 / 失焦权限复核：已核验网格在后台静默复核期间原样保留，
//! 只有复核证明权限或可见范围变化时才收回内容。

use fullfold_core::apple_photos::PhotoPermission;

use crate::state::quiet::AppleCheckAction;
use crate::*;

/// 静默复核后台拥塞后的受控指数退避：首次 1s，逐次翻倍，上限 30s。
pub(crate) const APPLE_RECHECK_RETRY_BASE_MS: u64 = 1_000;
pub(crate) const APPLE_RECHECK_RETRY_MAX_MS: u64 = 30_000;

pub(crate) fn apple_recheck_retry_delay_ms(attempt: u8) -> u64 {
    let shift = attempt.saturating_sub(1).min(5);
    (APPLE_RECHECK_RETRY_BASE_MS << shift).min(APPLE_RECHECK_RETRY_MAX_MS)
}

/// 窗口重新激活时对 iCloud 照片权限复核的处理方式（纯状态决策，供单测覆盖）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppleActivationCheck {
    /// 不派发复核（未在 Apple 仓库 / 授权弹窗在途 / 同代已核验或已在复核）。
    Skip,
    /// 后台静默复核：保留现有网格画面，只在权限或范围变化时更新状态。
    Silent,
    /// 尚无已核验网格（首载 / 引导 / 重扫）：沿用原有轻量核验流程，仅在结果变化时结算。
    Blocking,
    /// 从系统设置返回但当前无已核验网格：按原流程清空后重新核对权限。
    ResetAndCheck,
}

/// 决定窗口重新激活时的复核方式。
///
/// 关键约束：已核验可读且网格就绪时，无论前台代际是否推进、是否刚从系统设置返回，
/// 都只做不遮挡网格的静默复核，绝不清回「正在检查照片访问权限…」白屏。
pub(crate) fn apple_activation_check_plan(
    apple_active: bool,
    auth_pending: bool,
    has_active_foreground: bool,
    trusted_readable_content: bool,
    grid_ready: bool,
    forced_recheck: bool,
    same_epoch_verified: bool,
    already_checking: bool,
    pending_scan_same_epoch: bool,
) -> AppleActivationCheck {
    if !apple_active || auth_pending || !has_active_foreground || already_checking {
        return AppleActivationCheck::Skip;
    }
    if !forced_recheck && (same_epoch_verified || pending_scan_same_epoch) {
        return AppleActivationCheck::Skip;
    }
    if trusted_readable_content && grid_ready {
        return AppleActivationCheck::Silent;
    }
    if forced_recheck {
        AppleActivationCheck::ResetAndCheck
    } else {
        AppleActivationCheck::Blocking
    }
}

/// `handle_apple_photos_checked` 的纯决策结果（不含状态写入与后台派发）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppleCheckedOutcome {
    /// 不属于当前 Apple 仓库 / 当前扫描代次 / 当前前台代际或非在途核验：忽略。
    Ignore,
    /// 后台拥塞且已有可信网格：保留旧网格、清在途并进入受控退避补查。
    DeferredRetry,
    /// 后台拥塞且无可信网格：清空旧内容并进入错误态。
    BusyError,
    /// 核验通过：按 `AppleCheckAction` 结算 / 接管 / 恢复 / 展示。
    Action(AppleCheckAction),
}

/// 轻量权限核验回包决策的全部输入（纯数据，便于直接覆盖状态机分支）。
#[derive(Clone, Copy, Debug)]
pub(crate) struct AppleCheckedInput {
    pub(crate) apple_active: bool,
    pub(crate) repo_current: bool,
    pub(crate) active_foreground_epoch: Option<u64>,
    pub(crate) epoch: u64,
    pub(crate) checking: Option<(u64, u64)>,
    pub(crate) generation: u64,
    pub(crate) trusted_readable_content: bool,
    pub(crate) grid_ready: bool,
    pub(crate) scan_running: bool,
    pub(crate) has_gallery: bool,
    pub(crate) result: Option<(PhotoPermission, bool)>,
}

pub(crate) fn apple_checked_outcome(input: &AppleCheckedInput) -> AppleCheckedOutcome {
    if !input.apple_active
        || !input.repo_current
        || input.active_foreground_epoch != Some(input.epoch)
        || input.checking != Some((input.epoch, input.generation))
    {
        return AppleCheckedOutcome::Ignore;
    }
    match input.result {
        None if input.trusted_readable_content && input.grid_ready => {
            AppleCheckedOutcome::DeferredRetry
        }
        None => AppleCheckedOutcome::BusyError,
        Some((permission, unchanged)) => AppleCheckedOutcome::Action(
            crate::state::quiet::apple_check_action(
                unchanged,
                permission,
                input.scan_running,
                input.has_gallery,
            ),
        ),
    }
}

impl AppView {
    /// 窗口重新激活：核验授权是否变化；已核验可读的网格静默复核、不遮挡画面。
    pub(crate) fn recheck_apple_photos_on_activation(&mut self, cx: &mut Context<Self>) {
        self.recheck_apple_photos_on_activation_inner(true, cx);
    }

    fn recheck_apple_photos_on_activation_inner(
        &mut self,
        from_activation: bool,
        cx: &mut Context<Self>,
    ) {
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
        let forced = std::mem::take(&mut self.quiet.apple.recheck_on_activation);
        let Some(epoch) = crate::platform::apple_photos::active_foreground_epoch() else {
            if forced {
                self.quiet.apple.recheck_on_activation = true;
            }
            return;
        };
        let generation = self.quiet.scan_generation;
        let grid_ready = matches!(
            self.quiet.phase,
            ui::quiet_gallery_view::QuietGalleryPhase::Ready(_)
        ) && self.quiet.apple.permission.can_read();
        let retry_pending = self.quiet.apple.recheck_retry_pending();
        let plan = apple_activation_check_plan(
            true,
            self.quiet.apple.auth_pending,
            true,
            self.quiet.apple.trusted_readable_content(),
            grid_ready,
            forced,
            !retry_pending && self.quiet.apple.checked_epoch == epoch,
            self.quiet.apple.checking == Some((epoch, generation)),
            !retry_pending && self.quiet.pending && self.quiet.apple.scan_epoch == epoch,
        );
        match plan {
            AppleActivationCheck::Skip => {}
            AppleActivationCheck::ResetAndCheck => {
                self.block_apple_compare_previews(crate::ui::compare_window::apple::CompareAppleBlock::Verifying, cx);
                self.begin_apple_permission_check(&repo_id);
                self.arm_apple_recheck_hint(cx);
                cx.notify();
            }
            AppleActivationCheck::Silent | AppleActivationCheck::Blocking => {
                if from_activation {
                    self.quiet.apple.clear_recheck_retry();
                }
                let previous = self.quiet.apple.permission;
                let limited_ids = if previous.is_limited() {
                    self.quiet.apple_known_limited_ids(&repo_id)
                } else {
                    None
                };
                self.quiet.apple.checking = Some((epoch, generation));
                self.bg.send(Job::ApplePhotosCheck {
                    repo_id,
                    generation,
                    epoch,
                    previous,
                    limited_ids,
                });
                if plan == AppleActivationCheck::Blocking {
                    self.arm_apple_recheck_hint(cx);
                }
                cx.notify();
            }
        }
    }

    /// 静默复核被后台拥塞拒绝后，按受控指数退避补查，避免撤权后无限期不复核。
    fn arm_apple_recheck_retry(&mut self, delay_ms: u64, token: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(delay_ms))
                .await;
            let _ = this.update(cx, |this, cx| {
                this.retry_apple_photos_check_after_congestion(token, cx);
            });
        })
        .detach();
    }

    fn retry_apple_photos_check_after_congestion(
        &mut self,
        token: u64,
        cx: &mut Context<Self>,
    ) {
        if !self.is_apple_repo_active()
            || self.quiet.apple.checking.is_some()
            || self.quiet.apple.auth_pending
            || !self.quiet.apple.recheck_retry_pending()
            || self.quiet.apple.recheck_retry_token() != token
        {
            return;
        }
        // 失焦时保留待补查标记，下次窗口激活会继续补查；前台时才派发。
        if crate::platform::apple_photos::active_foreground_epoch().is_none() {
            return;
        }
        self.recheck_apple_photos_on_activation_inner(false, cx);
    }

    /// 轻量权限核验回包：已核验网格的静默复核只在权限或范围确实变化时更新状态。
    pub(crate) fn handle_apple_photos_checked(
        &mut self,
        repo_id: String,
        generation: u64,
        epoch: u64,
        result: Option<(fullfold_core::apple_photos::PhotoPermission, bool)>,
        cx: &mut Context<Self>,
    ) {
        let grid_ready = matches!(
            self.quiet.phase,
            ui::quiet_gallery_view::QuietGalleryPhase::Ready(_)
        );
        let outcome = apple_checked_outcome(&AppleCheckedInput {
            apple_active: self.is_apple_repo_active(),
            repo_current: self.quiet.scan_result_is_current(&repo_id, generation),
            active_foreground_epoch: crate::platform::apple_photos::active_foreground_epoch(),
            epoch,
            checking: self.quiet.apple.checking,
            generation,
            trusted_readable_content: self.quiet.apple.trusted_readable_content(),
            grid_ready,
            scan_running: self.quiet.scan_cancel.is_some(),
            has_gallery: self.quiet.phase.total().is_some(),
            result,
        });
        match outcome {
            AppleCheckedOutcome::Ignore => {}
            AppleCheckedOutcome::DeferredRetry => {
                let (attempt, token) = self.quiet.apple.defer_recheck_after_congestion();
                let delay_ms = apple_recheck_retry_delay_ms(attempt);
                self.arm_apple_recheck_retry(delay_ms, token, cx);
                cx.notify();
            }
            AppleCheckedOutcome::BusyError => {
                self.quiet.apple.checking = None;
                self.quiet.apple.reset_recheck_hint();
                self.discard_apple_photo_previews(cx);
                self.cancel_quiet_scan();
                self.quiet.prepare_apple_rescan(&repo_id);
                self.quiet.apple.permission_checked = false;
                self.quiet.apple.checking = None;
                self.quiet.apple.invalidate_content_verification();
                self.quiet.phase = ui::quiet_gallery_view::QuietGalleryPhase::Error(
                    crate::i18n::t("后台任务过多，请稍后重试").to_string(),
                );
                cx.notify();
            }
            AppleCheckedOutcome::Action(action) => {
                self.quiet.apple.checking = None;
                self.quiet.apple.reset_recheck_hint();
                let Some((permission, _)) = result else {
                    return;
                };
                self.quiet.apple.permission = permission;
                self.quiet.apple.permission_checked = true;
                if action == AppleCheckAction::Settle {
                    self.settle_apple_permission(&repo_id, permission, cx);
                } else {
                    let has_total = self.quiet.phase.total().is_some();
                    let cancel_scan =
                        self.quiet.apple.apply_checked_action(epoch, action, has_total);
                    if cancel_scan {
                        self.cancel_quiet_scan();
                    }
                    if action == AppleCheckAction::ResumeScan {
                        self.request_quiet_repo_scan(&repo_id);
                    }
                    self.retry_verifying_apple_compare(cx);
                }
                cx.notify();
            }
        }
    }
}
