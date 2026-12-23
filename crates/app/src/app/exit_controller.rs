//! 正常退出闸门的纯状态协调器（无 GPUI 窗口依赖，真实路径与隔离回归共用）。

use crate::state::media_notes::MediaNotesState;
use crate::state::video::VideoState;

/// 一次正常退出想达成的结果（纯状态，便于无窗口回归）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExitIntent {
    CloseWindow,
    QuitApp,
    /// 用户确认重启更新：先走完整退出保护，只有闸门放行后才启动安装/重启。
    RestartForUpdate,
}

/// 谁发起的退出：用户操作（关窗/⌘Q/重试）或系统正常终止（Dock/菜单/AppleEvent 等）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExitTrigger {
    User,
    PlatformTermination,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PendingExit {
    pub intent: ExitIntent,
    pub trigger: ExitTrigger,
}

/// 退出前必须跨过的异步等待闸门。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExitGate {
    /// 已选择「中断并退出」，等待后台停止下载并清理临时文件。
    WaitDownloadsAbort,
    /// 有活跃下载：先弹出现有下载退出保护弹窗等用户决定。
    WaitDownloads,
    /// 等待页内标注浮层把当前输入冲刷回宿主草稿（带超时）。
    WaitOverlayFlush,
    /// 等待已提交的媒体标注队列全部落盘。
    WaitMedia,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ExitBlockers {
    pub downloads_aborting: bool,
    pub downloads_need_guard: bool,
    pub overlay_flush_pending: bool,
    pub unsaved_drafts: bool,
    /// 阅读器未提交批注草稿（走「返回保存 / 放弃草稿并退出」确认层）。
    pub annotation_drafts: bool,
    pub pending_media_ops: bool,
    pub library_switch_in_flight: bool,
}

impl ExitBlockers {
    pub(crate) fn from_states(video: &VideoState, media: &MediaNotesState) -> Self {
        Self {
            downloads_aborting: video.close_guard_aborting,
            downloads_need_guard: video.has_active_downloads()
                && !video.allow_close_with_downloads,
            overlay_flush_pending: media.video_overlay_flush_barrier_pending(),
            unsaved_drafts:
                crate::app::media_notes_switch::media_notes_has_unsaved_drafts(media),
            annotation_drafts: false,
            pending_media_ops: media.has_pending_ops(),
            library_switch_in_flight: media.library_switch_in_flight,
        }
    }

    /// 合并阅读器批注草稿总数检查（`AppView::exit_blockers` 统一调用）。
    pub(crate) fn with_annotation_drafts(mut self, has_drafts: bool) -> Self {
        self.annotation_drafts = has_drafts;
        self
    }

    pub(crate) fn has_any(self) -> bool {
        self.downloads_aborting
            || self.downloads_need_guard
            || self.overlay_flush_pending
            || self.unsaved_drafts
            || self.annotation_drafts
            || self.pending_media_ops
            || self.library_switch_in_flight
    }
}

/// 退出请求的即时裁决。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExitDecision {
    AllowNow,
    Wait {
        pending: PendingExit,
        gate: ExitGate,
        /// 仅当新进入/续期媒体等待时返回看门狗令牌；重复请求不重启计时。
        watchdog: Option<u64>,
    },
    BlockedUnsavedDrafts {
        retry_intent: ExitIntent,
    },
    /// 阅读器未提交批注草稿：等待用户选择「返回保存」或「放弃草稿并退出」。
    ConfirmDiscardAnnotationDrafts {
        retry_intent: ExitIntent,
    },
    BlockedLibrarySwitch {
        retry_intent: ExitIntent,
    },
}

/// 闸门重新评估后的推进结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExitProgress {
    Idle,
    Waiting {
        pending: PendingExit,
        gate: ExitGate,
        watchdog: Option<u64>,
    },
    Complete(PendingExit),
    CancelUnsavedDrafts(PendingExit),
    ConfirmDiscardAnnotationDrafts(PendingExit),
    CancelLibrarySwitch(PendingExit),
    MediaFailed(PendingExit),
}

/// 批注草稿退出确认层的按键裁决（默认聚焦「返回保存」，回车不误弃稿）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExitDraftGuardKeyAction {
    Ignore,
    ReturnToSave,
    ToggleFocus,
    DiscardAndExit,
}

pub(crate) fn exit_draft_guard_key_action(
    key: &str,
    is_held: bool,
    has_modifier: bool,
    confirm_focused: bool,
) -> ExitDraftGuardKeyAction {
    if is_held || has_modifier {
        return ExitDraftGuardKeyAction::Ignore;
    }
    match key {
        "escape" => ExitDraftGuardKeyAction::ReturnToSave,
        "tab" | "left" | "right" | "shift-tab" => ExitDraftGuardKeyAction::ToggleFocus,
        "enter" | "return" | "space" => {
            if confirm_focused {
                ExitDraftGuardKeyAction::DiscardAndExit
            } else {
                ExitDraftGuardKeyAction::ReturnToSave
            }
        }
        _ => ExitDraftGuardKeyAction::Ignore,
    }
}

/// 纯状态退出协调器（无 GPUI 窗口依赖，真实路径与隔离回归共用）。
#[derive(Debug, Default)]
pub(crate) struct ExitController {
    pending: Option<PendingExit>,
    gate: Option<ExitGate>,
    retry_intent: Option<ExitIntent>,
    watchdog_token: Option<u64>,
    next_watchdog: u64,
    /// 是否有待回复的系统正常终止请求：每个请求从 Defer 到最终只消费一次。
    platform_reply_pending: bool,
    /// 批注草稿退出确认层是否打开。
    draft_guard: bool,
    /// 确认层危险按钮是否聚焦（默认 false，安全停在「返回保存」）。
    draft_guard_confirm_focused: bool,
}

impl ExitController {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub(crate) fn pending(&self) -> Option<PendingExit> {
        self.pending
    }

    pub(crate) fn gate(&self) -> Option<ExitGate> {
        self.gate
    }

    pub(crate) fn retry_intent(&self) -> Option<ExitIntent> {
        self.retry_intent
    }

    fn bump_watchdog(&mut self) -> u64 {
        self.next_watchdog = self.next_watchdog.wrapping_add(1).max(1);
        self.watchdog_token = Some(self.next_watchdog);
        self.next_watchdog
    }

    /// 平台终止已进入异步等待（AppKit CHECKING），必须且只能最终回复一次。
    pub(crate) fn arm_platform_reply(&mut self) {
        self.platform_reply_pending = true;
    }

    /// 取走唯一一次待回复的系统终止决定；重复调用/无等待会话返回 `None`。
    pub(crate) fn take_platform_reply(&mut self, allow: bool) -> Option<bool> {
        if !self.platform_reply_pending {
            return None;
        }
        self.platform_reply_pending = false;
        Some(allow)
    }

    /// 外部事件被拒绝但允许用户稍后重试：清掉在途等待，保留重试意图。
    pub(crate) fn block_with_retry(&mut self, intent: ExitIntent) {
        self.pending = None;
        self.gate = None;
        self.watchdog_token = None;
        self.retry_intent = Some(intent);
        self.draft_guard = false;
        self.draft_guard_confirm_focused = false;
    }

    pub(crate) fn draft_guard_open(&self) -> bool {
        self.draft_guard
    }

    pub(crate) fn draft_guard_confirm_focused(&self) -> bool {
        self.draft_guard_confirm_focused
    }

    pub(crate) fn toggle_draft_guard_confirm_focus(&mut self) {
        if self.draft_guard {
            self.draft_guard_confirm_focused = !self.draft_guard_confirm_focused;
        }
    }

    pub(crate) fn set_draft_guard_confirm_focus(&mut self, focused: bool) {
        if self.draft_guard {
            self.draft_guard_confirm_focused = focused;
        }
    }

    /// 「返回保存」：关闭确认层，草稿原样保留，取消退出且不留重试入口。
    pub(crate) fn cancel_draft_guard(&mut self) -> Option<ExitIntent> {
        if !self.draft_guard {
            return None;
        }
        self.draft_guard = false;
        self.draft_guard_confirm_focused = false;
        self.retry_intent.take()
    }

    /// 「放弃草稿并退出」：关闭确认层并返回待继续的退出意图（调用方清空草稿后重走统一闸门）。
    pub(crate) fn take_draft_guard_discard(&mut self) -> Option<ExitIntent> {
        if !self.draft_guard {
            return None;
        }
        self.draft_guard = false;
        self.draft_guard_confirm_focused = false;
        self.retry_intent
    }

    pub(crate) fn request(
        &mut self,
        intent: ExitIntent,
        trigger: ExitTrigger,
        blockers: ExitBlockers,
    ) -> ExitDecision {
        if let Some(pending) = &mut self.pending {
            // 重复请求幂等：只升级意图/触发源，不重排队列、不重启计时、不打开第二次弹窗。
            if intent == ExitIntent::RestartForUpdate
                || (intent == ExitIntent::QuitApp
                    && pending.intent == ExitIntent::CloseWindow)
            {
                pending.intent = intent;
            }
            if trigger == ExitTrigger::PlatformTermination {
                pending.trigger = ExitTrigger::PlatformTermination;
                self.platform_reply_pending = true;
            }
            return ExitDecision::Wait {
                pending: *pending,
                gate: self.gate.unwrap_or(ExitGate::WaitMedia),
                watchdog: None,
            };
        }
        let platform_waits = trigger == ExitTrigger::PlatformTermination;
        if blockers.library_switch_in_flight {
            // 切库在途优先安全拒绝：不开始下载弹窗/保存等待，不让 Open 完成时只剩 clear。
            self.block_with_retry(intent);
            return ExitDecision::BlockedLibrarySwitch { retry_intent: intent };
        }
        let wait_gate = |gate: ExitGate| ExitDecision::Wait {
            pending: PendingExit { intent, trigger },
            gate,
            watchdog: None,
        };
        if blockers.overlay_flush_pending {
            let pending = PendingExit { intent, trigger };
            self.begin_wait(pending, ExitGate::WaitOverlayFlush);
            if platform_waits {
                self.platform_reply_pending = true;
            }
            let watchdog = Some(self.bump_watchdog());
            return ExitDecision::Wait {
                pending,
                gate: ExitGate::WaitOverlayFlush,
                watchdog,
            };
        }
        if blockers.downloads_aborting {
            self.begin_wait(PendingExit { intent, trigger }, ExitGate::WaitDownloadsAbort);
            if platform_waits {
                self.platform_reply_pending = true;
            }
            return wait_gate(ExitGate::WaitDownloadsAbort);
        }
        if blockers.downloads_need_guard {
            self.begin_wait(PendingExit { intent, trigger }, ExitGate::WaitDownloads);
            if platform_waits {
                self.platform_reply_pending = true;
            }
            return wait_gate(ExitGate::WaitDownloads);
        }
        if blockers.annotation_drafts {
            // 未提交批注草稿：弹出安全确认层（返回保存 / 放弃草稿并退出），绝不静默丢弃。
            self.block_with_retry(intent);
            self.draft_guard = true;
            self.draft_guard_confirm_focused = false;
            return ExitDecision::ConfirmDiscardAnnotationDrafts { retry_intent: intent };
        }
        if blockers.unsaved_drafts {
            // 未提交草稿绝不擅自保存为正式笔记：取消退出、保留草稿并留下重试入口。
            self.block_with_retry(intent);
            return ExitDecision::BlockedUnsavedDrafts { retry_intent: intent };
        }
        if blockers.pending_media_ops {
            let pending = PendingExit { intent, trigger };
            self.begin_wait(pending, ExitGate::WaitMedia);
            if platform_waits {
                self.platform_reply_pending = true;
            }
            let watchdog = Some(self.bump_watchdog());
            return ExitDecision::Wait {
                pending,
                gate: ExitGate::WaitMedia,
                watchdog,
            };
        }
        self.gate = None;
        self.watchdog_token = None;
        self.retry_intent = None;
        self.draft_guard = false;
        self.draft_guard_confirm_focused = false;
        ExitDecision::AllowNow
    }

    fn begin_wait(&mut self, pending: PendingExit, gate: ExitGate) {
        self.pending = Some(pending);
        self.gate = Some(gate);
        self.retry_intent = None;
        self.watchdog_token = None;
        self.draft_guard = false;
        self.draft_guard_confirm_focused = false;
    }

    /// 某个等待条件变化后重新评估当前 pending 退出。
    pub(crate) fn recheck(
        &mut self,
        blockers: ExitBlockers,
        media_progress: bool,
    ) -> ExitProgress {
        let Some(pending) = self.pending else {
            return ExitProgress::Idle;
        };
        if blockers.library_switch_in_flight {
            self.pending = None;
            self.gate = None;
            self.watchdog_token = None;
            self.retry_intent = Some(pending.intent);
            return ExitProgress::CancelLibrarySwitch(pending);
        }
        if blockers.overlay_flush_pending {
            return self.advance_to_gate(pending, ExitGate::WaitOverlayFlush, media_progress);
        }
        if blockers.downloads_aborting {
            return self.advance_to_gate(pending, ExitGate::WaitDownloadsAbort, false);
        }
        if blockers.downloads_need_guard {
            return self.advance_to_gate(pending, ExitGate::WaitDownloads, false);
        }
        if blockers.annotation_drafts {
            self.pending = None;
            self.gate = None;
            self.watchdog_token = None;
            self.retry_intent = Some(pending.intent);
            self.draft_guard = true;
            self.draft_guard_confirm_focused = false;
            return ExitProgress::ConfirmDiscardAnnotationDrafts(pending);
        }
        if blockers.unsaved_drafts {
            self.pending = None;
            self.gate = None;
            self.watchdog_token = None;
            self.retry_intent = Some(pending.intent);
            return ExitProgress::CancelUnsavedDrafts(pending);
        }
        if blockers.pending_media_ops {
            return self.advance_to_gate(pending, ExitGate::WaitMedia, media_progress);
        }
        self.pending = None;
        self.gate = None;
        self.watchdog_token = None;
        self.retry_intent = None;
        ExitProgress::Complete(pending)
    }

    fn advance_to_gate(
        &mut self,
        pending: PendingExit,
        gate: ExitGate,
        media_progress: bool,
    ) -> ExitProgress {
        let previous = self.gate;
        self.gate = Some(gate);
        let watchdog = if matches!(gate, ExitGate::WaitMedia | ExitGate::WaitOverlayFlush) {
            if previous != Some(gate) || media_progress {
                Some(self.bump_watchdog())
            } else {
                None
            }
        } else {
            self.watchdog_token = None;
            None
        };
        ExitProgress::Waiting {
            pending,
            gate,
            watchdog,
        }
    }

    /// 媒体回包推进共享入口：非队首迟到回包不碰退出；队首失败立即取消并留重试。
    pub(crate) fn media_response_progress(
        &mut self,
        matched_front: bool,
        failed: bool,
        blockers: ExitBlockers,
    ) -> ExitProgress {
        if !matched_front {
            return ExitProgress::Idle;
        }
        if failed {
            return match self.cancel_with_retry() {
                Some(pending) => ExitProgress::MediaFailed(pending),
                None => ExitProgress::Idle,
            };
        }
        self.recheck(blockers, true)
    }

    /// 保存失败/其他取消但保留重试入口（队列与草稿由调用方保持原样）。
    pub(crate) fn cancel_with_retry(&mut self) -> Option<PendingExit> {
        let pending = self.pending.take()?;
        self.gate = None;
        self.watchdog_token = None;
        self.retry_intent = Some(pending.intent);
        self.draft_guard = false;
        self.draft_guard_confirm_focused = false;
        Some(pending)
    }

    /// 用户在下载保护弹窗选择继续留在软件：彻底取消退出，不保留重试入口。
    pub(crate) fn cancel_user_dismiss(&mut self) -> Option<PendingExit> {
        let pending = self.pending.take()?;
        self.gate = None;
        self.watchdog_token = None;
        self.retry_intent = None;
        self.draft_guard = false;
        self.draft_guard_confirm_focused = false;
        Some(pending)
    }

    /// 看门狗到期：只取消当前等待，绝不清队列、不放弃草稿；令牌过期的旧计时器无效。
    pub(crate) fn timeout_watchdog(&mut self, token: u64) -> Option<PendingExit> {
        if !matches!(self.gate, Some(ExitGate::WaitMedia | ExitGate::WaitOverlayFlush))
            || self.watchdog_token != Some(token)
        {
            return None;
        }
        self.cancel_with_retry()
    }
}

#[cfg(test)]
#[path = "../../tests/unit/exit_annotation_draft_tests.rs"]
mod exit_annotation_draft_tests;
