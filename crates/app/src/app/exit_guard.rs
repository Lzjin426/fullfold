//! 正常退出闸门：⌘Q、退出菜单/系统正常终止、最后关窗都先异步排空已提交保存。
//!
//! 关键约束（按真实 GPUI/AppKit 退出链核对）：
//! - `on_app_quit` 在 `App::shutdown` 里执行，已不可取消，且只有 200ms 等待预算；
//!   绝不能在那里阻塞等待保存或把它当作退出前的安全闸门。
//! - macOS 唯一可取消的系统正常退出点是 `NSApplicationDelegate` 的
//!   `applicationShouldTerminate:`（见 `platform::quit_guard`）；返回
//!   `NSTerminateLater` 后由主线程异步决定 `replyToApplicationShouldTerminate:`。
//! - 关窗/⌘Q 走本模块统一协调器：先把当前编辑框文字同步进草稿，再依次检查
//!   下载退出保护、未提交草稿、已提交媒体标注队列；保存失败或超时只取消退出并保留
//!   队列与草稿，提供「重试退出」入口，绝不自动保存草稿为正式笔记。
//! - 等待全程异步、可取消、幂等；不吞其他后台消息（消息仍走正常 `pump_bg`）。

use std::time::Duration;

use crate::platform::quit_guard::PlatformTerminateDecision;
use crate::state::media_notes::MediaNotesState;
use crate::state::video::VideoState;
use crate::ui::notifications::NoticeAction;
use crate::*;

/// 退出等待相关提示卡共用的 key（等待中、失败/超时取消、草稿阻止都原地更新）。
pub(crate) const EXIT_NOTICE_KEY: &str = "media-note-exit";
/// 等待已提交保存的单笔看门狗时长：每次成功回包都会续期，不能设成 1.5 秒固定总超时。
pub(crate) const EXIT_MEDIA_WAIT_TIMEOUT: Duration = Duration::from_secs(10);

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
    /// 等待已提交的媒体标注队列全部落盘。
    WaitMedia,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ExitBlockers {
    pub downloads_aborting: bool,
    pub downloads_need_guard: bool,
    pub unsaved_drafts: bool,
    pub pending_media_ops: bool,
    pub library_switch_in_flight: bool,
}

impl ExitBlockers {
    pub(crate) fn from_states(video: &VideoState, media: &MediaNotesState) -> Self {
        Self {
            downloads_aborting: video.close_guard_aborting,
            downloads_need_guard: video.has_active_downloads()
                && !video.allow_close_with_downloads,
            unsaved_drafts:
                crate::app::media_notes_switch::media_notes_has_unsaved_drafts(media),
            pending_media_ops: media.has_pending_ops(),
            library_switch_in_flight: media.library_switch_in_flight,
        }
    }

    pub(crate) fn has_any(self) -> bool {
        self.downloads_aborting || self.downloads_need_guard || self.unsaved_drafts
            || self.pending_media_ops || self.library_switch_in_flight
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
    CancelLibrarySwitch(PendingExit),
    MediaFailed(PendingExit),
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
    pub(crate) fn arm_platform_reply(&mut self) { self.platform_reply_pending = true; }

    /// 取走唯一一次待回复的系统终止决定；重复调用/无等待会话返回 `None`。
    pub(crate) fn take_platform_reply(&mut self, allow: bool) -> Option<bool> {
        if !self.platform_reply_pending { return None; }
        self.platform_reply_pending = false;
        Some(allow)
    }

    /// 外部事件被拒绝但允许用户稍后重试：清掉在途等待，保留重试意图。
    pub(crate) fn block_with_retry(&mut self, intent: ExitIntent) {
        self.pending = None;
        self.gate = None;
        self.watchdog_token = None;
        self.retry_intent = Some(intent);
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
        ExitDecision::AllowNow
    }

    fn begin_wait(&mut self, pending: PendingExit, gate: ExitGate) {
        self.pending = Some(pending);
        self.gate = Some(gate);
        self.retry_intent = None;
        self.watchdog_token = None;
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
        if blockers.downloads_aborting {
            return self.advance_to_gate(pending, ExitGate::WaitDownloadsAbort, false);
        }
        if blockers.downloads_need_guard {
            return self.advance_to_gate(pending, ExitGate::WaitDownloads, false);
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
        let watchdog = if gate == ExitGate::WaitMedia {
            if previous != Some(ExitGate::WaitMedia) || media_progress {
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
        Some(pending)
    }

    /// 用户在下载保护弹窗选择继续留在软件：彻底取消退出，不保留重试入口。
    pub(crate) fn cancel_user_dismiss(&mut self) -> Option<PendingExit> {
        let pending = self.pending.take()?;
        self.gate = None;
        self.watchdog_token = None;
        self.retry_intent = None;
        Some(pending)
    }

    /// 看门狗到期：只取消当前等待，绝不清队列、不放弃草稿；令牌过期的旧计时器无效。
    pub(crate) fn timeout_watchdog(&mut self, token: u64) -> Option<PendingExit> {
        if self.gate != Some(ExitGate::WaitMedia) || self.watchdog_token != Some(token) {
            return None;
        }
        self.cancel_with_retry()
    }

}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExitOutcome {
    AllowedNow,
    Waiting,
    BlockedUnsavedDrafts,
    BlockedLibrarySwitch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExitCancelReason {
    SaveFailed,
    Timeout,
    UnsavedDrafts,
    LibrarySwitch,
}

impl AppView {
    fn exit_blockers(&self) -> ExitBlockers {
        ExitBlockers::from_states(&self.video, &self.media_notes)
    }

    /// 所有可控退出入口统一经过这里：先同步当前编辑框文字，再交协调器裁决。
    pub(crate) fn request_exit_outcome(
        &mut self,
        intent: ExitIntent,
        trigger: ExitTrigger,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ExitOutcome {
        if self.update_restart.is_launching() { return ExitOutcome::Waiting; }
        // 必须先同步编辑框里尚未写回草稿的最新文字（含未提交内容），再判断是否有草稿。
        self.sync_media_note_editor_text(cx);
        let blockers = self.exit_blockers();
        match self.exit.request(intent, trigger, blockers) {
            ExitDecision::AllowNow => {
                self.notices.remove_card(EXIT_NOTICE_KEY);
                ExitOutcome::AllowedNow
            }
            ExitDecision::BlockedUnsavedDrafts { .. } => {
                self.notify_important(
                    EXIT_NOTICE_KEY,
                    crate::i18n::t("有未保存的标注草稿，已取消退出"),
                    crate::i18n::t("有未保存的标注草稿，请先保存或取消后再退出").to_string(),
                    true,
                    Some(NoticeAction::RetryExit),
                );
                cx.notify();
                ExitOutcome::BlockedUnsavedDrafts
            }
            ExitDecision::BlockedLibrarySwitch { .. } => {
                self.notify_important(
                    EXIT_NOTICE_KEY,
                    crate::i18n::t("已取消退出"),
                    crate::i18n::t("正在切换储存库，已取消退出；请稍候重试。").to_string(),
                    true,
                    Some(NoticeAction::RetryExit),
                );
                cx.notify();
                ExitOutcome::BlockedLibrarySwitch
            }
            ExitDecision::Wait {
                pending,
                gate,
                watchdog,
            } => {
                // 退出优先：不再放行此前延后的切库，也不在等待期间切库。
                self.media_notes.deferred_library_switch = None;
                self.enter_exit_wait(pending, gate, watchdog, window, cx);
                ExitOutcome::Waiting
            }
        }
    }

    fn enter_exit_wait(
        &mut self,
        pending: PendingExit,
        gate: ExitGate,
        watchdog: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match gate {
            ExitGate::WaitDownloadsAbort | ExitGate::WaitDownloads => {
                self.notices.remove_card(EXIT_NOTICE_KEY);
                if !self.video.close_guard_open {
                    self.open_video_close_guard(cx);
                    self.grid_focus.focus(window, cx);
                }
            }
            ExitGate::WaitMedia => {
                self.dispatch_next_media_note_op();
                let title = match pending.intent {
                    ExitIntent::QuitApp => crate::i18n::t("正在保存标注，保存完成后自动退出"),
                    ExitIntent::RestartForUpdate => {
                        crate::i18n::t("正在保存标注，保存完成后安装更新并重启")
                    }
                    ExitIntent::CloseWindow => {
                        crate::i18n::t("正在保存标注，保存完成后自动关闭窗口")
                    }
                };
                self.notify_important(
                    EXIT_NOTICE_KEY,
                    title,
                    crate::i18n::t("正在保存标注，请稍候；保存失败或超时会取消退出并保留草稿。").to_string(),
                    false,
                    None,
                );
                if let Some(token) = watchdog {
                    self.arm_exit_watchdog(token, cx);
                }
            }
        }
        cx.notify();
    }

    fn arm_exit_watchdog(&mut self, token: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(EXIT_MEDIA_WAIT_TIMEOUT)
                .await;
            let _ = this.update(cx, |this, cx| {
                this.on_exit_watchdog_timeout(token, cx);
            });
        })
        .detach();
    }

    fn on_exit_watchdog_timeout(&mut self, token: u64, cx: &mut Context<Self>) {
        let Some(pending) = self.exit.timeout_watchdog(token) else {
            return;
        };
        self.cancel_pending_exit(pending, ExitCancelReason::Timeout, cx);
    }

    /// 媒体回包到达后的统一推进（真实入口与隔离测试共享 `media_response_progress`）。
    pub(crate) fn on_media_notes_response_for_exit(
        &mut self,
        matched_front: bool,
        failed: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !matched_front {
            return;
        }
        self.sync_media_note_editor_text(cx);
        let blockers = self.exit_blockers();
        match self.exit.media_response_progress(true, failed, blockers) {
            ExitProgress::Idle => {}
            ExitProgress::Waiting {
                pending,
                gate,
                watchdog,
            } => self.enter_exit_wait(pending, gate, watchdog, window, cx),
            ExitProgress::Complete(pending) => self.complete_pending_exit(pending, window, cx),
            ExitProgress::CancelUnsavedDrafts(pending) => {
                self.cancel_pending_exit(pending, ExitCancelReason::UnsavedDrafts, cx)
            }
            ExitProgress::CancelLibrarySwitch(pending) => {
                self.cancel_pending_exit(pending, ExitCancelReason::LibrarySwitch, cx)
            }
            ExitProgress::MediaFailed(pending) => {
                self.cancel_pending_exit(pending, ExitCancelReason::SaveFailed, cx)
            }
        }
        cx.notify();
    }

    /// 下载清理完成、重试退出等事件重新评估所有闸门。
    pub(crate) fn advance_exit_gate(
        &mut self,
        media_progress: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.exit.has_pending() {
            return;
        }
        self.sync_media_note_editor_text(cx);
        let blockers = self.exit_blockers();
        match self.exit.recheck(blockers, media_progress) {
            ExitProgress::Idle => {}
            ExitProgress::Waiting {
                pending,
                gate,
                watchdog,
            } => self.enter_exit_wait(pending, gate, watchdog, window, cx),
            ExitProgress::Complete(pending) => self.complete_pending_exit(pending, window, cx),
            ExitProgress::CancelUnsavedDrafts(pending) => {
                self.cancel_pending_exit(pending, ExitCancelReason::UnsavedDrafts, cx)
            }
            ExitProgress::CancelLibrarySwitch(pending) => {
                self.cancel_pending_exit(pending, ExitCancelReason::LibrarySwitch, cx)
            }
            ExitProgress::MediaFailed(pending) => {
                self.cancel_pending_exit(pending, ExitCancelReason::SaveFailed, cx)
            }
        }
        cx.notify();
    }

    fn complete_pending_exit(
        &mut self,
        pending: PendingExit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.notices.remove_card(EXIT_NOTICE_KEY);
        self.media_notes.deferred_library_switch = None;
        match pending.intent {
            ExitIntent::RestartForUpdate => {
                // 更新安装/重启只在全部退出保护放行后启动；系统终止回复延后到真正提交退出。
                self.start_authorized_update_restart(cx);
            }
            ExitIntent::CloseWindow => {
                if self.reply_platform_if_pending(true) {
                    return;
                }
                self.finalize_window_close(window, cx);
                window.remove_window();
            }
            ExitIntent::QuitApp => {
                if self.reply_platform_if_pending(true) {
                    return;
                }
                self.finalize_app_quit_cleanup();
                cx.quit();
            }
        }
    }

    fn cancel_pending_exit(
        &mut self,
        _pending: PendingExit,
        reason: ExitCancelReason,
        cx: &mut Context<Self>,
    ) {
        let _ = self.reply_platform_if_pending(false);
        if self.video.close_guard_open && !self.video.close_guard_aborting {
            self.video.close_guard_open = false;
        }
        let (title, body) = match reason {
            ExitCancelReason::SaveFailed => (
                crate::i18n::t("已取消退出"),
                crate::i18n::t("有标注未能保存，窗口保持打开，草稿已保留可重试。").to_string(),
            ),
            ExitCancelReason::Timeout => (
                crate::i18n::t("已取消退出"),
                crate::i18n::t("等待保存超时，已取消退出；保存队列和草稿都已保留，可重试退出。")
                    .to_string(),
            ),
            ExitCancelReason::UnsavedDrafts => (
                crate::i18n::t("有未保存的标注草稿，已取消退出"),
                crate::i18n::t("有未保存的标注草稿，请先保存或取消后再退出").to_string(),
            ),
            ExitCancelReason::LibrarySwitch => (
                crate::i18n::t("已取消退出"),
                crate::i18n::t("正在切换储存库，已取消退出；切换完成后可重试退出。").to_string(),
            ),
        };
        // 失败不只写日志：持久通知卡明确告知取消原因、保留内容，并提供重试退出入口。
        let action = self
            .exit
            .retry_intent()
            .map(|_| NoticeAction::RetryExit);
        self.notify_important(EXIT_NOTICE_KEY, title, body, true, action);
        cx.notify();
    }

    fn reply_platform_termination(&mut self, allow: bool) {
        crate::platform::quit_guard::reply_termination(allow);
    }

    /// 唯一消费待回复系统终止请求的入口：有等待会话时回复一次并返回 true。
    pub(crate) fn reply_platform_if_pending(&mut self, allow: bool) -> bool {
        if let Some(allow) = self.exit.take_platform_reply(allow) {
            self.reply_platform_termination(allow);
            true
        } else {
            false
        }
    }

    /// 最终提交退出（更新安装完成或提交后重启）：消费待回复系统请求或调用 cx.quit 一次。
    pub(crate) fn finish_committed_app_quit(&mut self, cx: &mut Context<Self>) {
        self.notices.remove_card(EXIT_NOTICE_KEY);
        self.media_notes.deferred_library_switch = None;
        self.finalize_app_quit_cleanup();
        if self.reply_platform_if_pending(true) {
            return;
        }
        cx.quit();
    }

    /// 资料库挂载成功时统一清理旧退出等待：绝不静默丢弃待回复的系统终止请求。
    pub(crate) fn settle_exit_for_library_switch(&mut self, cx: &mut Context<Self>) {
        if let Some(pending) = self.exit.cancel_with_retry() {
            self.cancel_pending_exit(pending, ExitCancelReason::LibrarySwitch, cx);
        } else if self.exit.retry_intent().is_some() {
            self.notify_important(
                EXIT_NOTICE_KEY,
                crate::i18n::t("已取消退出"),
                crate::i18n::t("储存库已切换，退出已取消，可重试退出。").to_string(),
                true,
                Some(NoticeAction::RetryExit),
            );
        } else {
            self.notices.remove_card(EXIT_NOTICE_KEY);
        }
        cx.notify();
    }

    /// 下载保护弹窗选择「继续留在软件下载」：取消当前退出（若有）并拒绝系统终止。
    pub(crate) fn on_video_guard_dismissed(&mut self, cx: &mut Context<Self>) {
        let canceled = self.exit.cancel_user_dismiss();
        if let Some(canceled) = canceled {
            let _ = self.reply_platform_if_pending(false);
            self.update_restart.cancel_pending();
            self.notices.remove_card(EXIT_NOTICE_KEY);
            self.show_notice(crate::i18n::t("已取消退出").into());
        }
        cx.notify();
    }

    /// 用户点击通知卡「重试退出」：绝不自动保存未提交草稿，只重新走统一闸门。
    pub(crate) fn retry_exit_from_notice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(intent) = self.exit.retry_intent() else {
            return;
        };
        if intent == ExitIntent::RestartForUpdate {
            self.retry_update_restart(window, cx);
            return;
        }
        match self.request_exit_outcome(intent, ExitTrigger::User, window, cx) {
            ExitOutcome::AllowedNow => match intent {
                ExitIntent::CloseWindow => {
                    self.finalize_window_close(window, cx);
                    window.remove_window();
                }
                ExitIntent::QuitApp => {
                    self.finalize_app_quit_cleanup();
                    cx.quit();
                }
                ExitIntent::RestartForUpdate => unreachable!(),
            },
            ExitOutcome::Waiting
            | ExitOutcome::BlockedUnsavedDrafts
            | ExitOutcome::BlockedLibrarySwitch => {}
        }
        cx.notify();
    }

    /// 用户触发的应用退出（macOS ⌘Q 及未来菜单绑定）。
    pub(crate) fn request_app_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.request_exit_outcome(ExitIntent::QuitApp, ExitTrigger::User, window, cx) {
            ExitOutcome::AllowedNow => {
                self.finalize_app_quit_cleanup();
                cx.quit();
            }
            ExitOutcome::Waiting
            | ExitOutcome::BlockedUnsavedDrafts
            | ExitOutcome::BlockedLibrarySwitch => {}
        }
        cx.notify();
    }

    /// macOS 系统正常终止（`[NSApp terminate:]`）入口：返回 Allow/Cancel/Defer 给平台钩子。
    pub(crate) fn handle_platform_terminate_request(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PlatformTerminateDecision {
        if let Some(decision) = self.handle_update_restart_platform_termination(window, cx) {
            return decision;
        }
        let decision = match self.request_exit_outcome(
            ExitIntent::QuitApp,
            ExitTrigger::PlatformTermination,
            window,
            cx,
        ) {
            ExitOutcome::AllowedNow => {
                self.finalize_app_quit_cleanup();
                PlatformTerminateDecision::Allow
            }
            ExitOutcome::Waiting => PlatformTerminateDecision::Defer,
            ExitOutcome::BlockedUnsavedDrafts | ExitOutcome::BlockedLibrarySwitch => {
                PlatformTerminateDecision::Cancel
            }
        };
        if decision != PlatformTerminateDecision::Allow {
            // 从 Dock / 系统菜单触发时应用可能被隐藏或最小化：把主窗置前，保证保护弹窗与重试卡可见。
            crate::platform::shortcut_window::set_main_window_visible(window, cx, true, None);
        }
        decision
    }

    pub(crate) fn finalize_app_quit_cleanup(&mut self) {
        self.cancel_apple_auto_requests();
        self.flush_pending_window_bounds();
    }

    /// 根捕获/冒泡共用的 macOS ⌘Q 入口：同步编辑框、走统一退出协调器，绝不直接保存。
    pub(crate) fn handle_app_quit_shortcut(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !is_app_quit_shortcut(
            ev.keystroke.key.as_str(),
            ev.keystroke.modifiers,
            crate::platform::caps().is_macos,
            ev.is_held,
        ) {
            return false;
        }
        cx.stop_propagation();
        self.request_app_quit(window, cx);
        true
    }
}

/// 仅系统正常终止会话需要回复 AppKit：完成回复 YES、失败/取消回复 NO。
pub(crate) fn termination_reply_for(trigger: ExitTrigger, allow: bool) -> Option<bool> {
    (trigger == ExitTrigger::PlatformTermination).then_some(allow)
}

#[cfg(not(target_family = "wasm"))]
pub(crate) use crate::app::exit_shortcut::intercept_app_quit_keystroke;
pub(crate) use crate::app::exit_shortcut::is_app_quit_shortcut;
