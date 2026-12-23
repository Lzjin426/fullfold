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
use crate::ui::notifications::NoticeAction;
use crate::*;

/// 退出等待相关提示卡共用的 key（等待中、失败/超时取消、草稿阻止都原地更新）。
pub(crate) const EXIT_NOTICE_KEY: &str = "media-note-exit";
/// 等待已提交保存的单笔看门狗时长：每次成功回包都会续期，不能设成 1.5 秒固定总超时。
pub(crate) const EXIT_MEDIA_WAIT_TIMEOUT: Duration = Duration::from_secs(10);

pub(crate) use crate::app::exit_controller::{
    ExitBlockers, ExitController, ExitDecision, ExitDraftGuardKeyAction, ExitGate, ExitIntent,
    ExitProgress, ExitTrigger, PendingExit, exit_draft_guard_key_action,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExitOutcome {
    AllowedNow,
    Waiting,
    BlockedUnsavedDrafts,
    /// 阅读器未提交批注草稿：已弹出「返回保存 / 放弃草稿并退出」确认层。
    ConfirmDiscardAnnotationDrafts,
    BlockedLibrarySwitch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExitCancelReason {
    SaveFailed,
    Timeout,
    OverlayFlushTimeout,
    UnsavedDrafts,
    LibrarySwitch,
}

impl AppView {
    fn exit_blockers(&self) -> ExitBlockers {
        ExitBlockers::from_states(&self.video, &self.media_notes)
            .with_annotation_drafts(self.annotation_drafts.has_drafts())
    }

    /// 所有可控退出入口统一经过这里：先同步当前编辑框文字，再交协调器裁决。
    pub(crate) fn request_exit_outcome(
        &mut self,
        intent: ExitIntent,
        trigger: ExitTrigger,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> ExitOutcome {
        if self.update_restart.is_launching() {
            if self.update_restart.is_installing_or_relaunching() {
                // 安装/重启阶段不能静默吞掉关窗与退出：给出可见提示，避免用户误以为死机。
                self.notify_important(
                    EXIT_NOTICE_KEY,
                    crate::i18n::t("正在安装更新"),
                    crate::i18n::t("更新安装完成后会自动重启，请稍候。").to_string(),
                    false,
                    None,
                );
                cx.notify();
            }
            return ExitOutcome::Waiting;
        }
        // 必须先同步编辑框里尚未写回草稿的最新文字（含未提交内容），再判断是否有草稿。
        self.sync_media_note_editor_text(cx);
        self.sync_active_annotation_draft(cx);
        // 灯箱页内浮层有未同步输入时，先向页面发冲刷握手并等待 ACK（带超时），绝不直接放行退出。
        if !self.ensure_video_overlay_flush_started(cx) {
            self.notify_important(
                EXIT_NOTICE_KEY,
                crate::i18n::t("有未保存的标注草稿，已取消退出"),
                crate::i18n::t("页内标注草稿尚未同步到主窗口，请先关闭编辑或稍后重试退出。")
                    .to_string(),
                true,
                Some(NoticeAction::RetryExit),
            );
            cx.notify();
            return ExitOutcome::BlockedUnsavedDrafts;
        }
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
            ExitDecision::ConfirmDiscardAnnotationDrafts { .. } => {
                self.open_exit_draft_guard(window, cx);
                ExitOutcome::ConfirmDiscardAnnotationDrafts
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
            ExitGate::WaitOverlayFlush => {
                let title = match pending.intent {
                    ExitIntent::QuitApp => crate::i18n::t("正在同步标注草稿，同步完成后自动退出"),
                    ExitIntent::RestartForUpdate => {
                        crate::i18n::t("正在同步标注草稿，同步完成后安装更新并重启")
                    }
                    ExitIntent::CloseWindow => {
                        crate::i18n::t("正在同步标注草稿，同步完成后自动关闭窗口")
                    }
                };
                self.notify_important(
                    EXIT_NOTICE_KEY,
                    title,
                    crate::i18n::t("正在同步页内标注草稿，请稍候；超时会取消退出并保留内容。")
                        .to_string(),
                    false,
                    None,
                );
                if let Some(token) = watchdog {
                    self.arm_exit_watchdog(token, cx);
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
        let gate = self.exit.gate();
        let Some(pending) = self.exit.timeout_watchdog(token) else {
            return;
        };
        let reason = if gate == Some(ExitGate::WaitOverlayFlush) {
            ExitCancelReason::OverlayFlushTimeout
        } else {
            ExitCancelReason::Timeout
        };
        self.cancel_pending_exit(pending, reason, cx);
    }

    /// 页内草稿冲刷超时：立即取消当前退出等待，保留内容并提供重试入口。
    pub(crate) fn abort_exit_for_overlay_flush_timeout(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.exit.cancel_with_retry() else {
            return;
        };
        self.cancel_pending_exit(pending, ExitCancelReason::OverlayFlushTimeout, cx);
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
            ExitProgress::ConfirmDiscardAnnotationDrafts(_pending) => {
                self.open_exit_draft_guard(window, cx);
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
            ExitProgress::ConfirmDiscardAnnotationDrafts(_pending) => {
                self.open_exit_draft_guard(window, cx);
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
                crate::platform::quit_guard::request_app_terminate(cx);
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
            ExitCancelReason::OverlayFlushTimeout => (
                crate::i18n::t("已取消退出"),
                crate::i18n::t("同步页内标注草稿超时，已取消退出；内容已保留，可重试退出。")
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

    /// 最终提交退出（更新安装完成或提交后重启）：消费待回复系统请求或经统一入口退出。
    pub(crate) fn finish_committed_app_quit(&mut self, cx: &mut Context<Self>) {
        self.notices.remove_card(EXIT_NOTICE_KEY);
        self.media_notes.deferred_library_switch = None;
        self.finalize_app_quit_cleanup();
        crate::platform::quit_guard::arm_commit_exit_watchdog();
        if self.reply_platform_if_pending(true) {
            return;
        }
        crate::platform::quit_guard::request_app_terminate(cx);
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
                    crate::platform::quit_guard::request_app_terminate(cx);
                }
                ExitIntent::RestartForUpdate => unreachable!(),
            },
            ExitOutcome::Waiting
            | ExitOutcome::BlockedUnsavedDrafts
            | ExitOutcome::ConfirmDiscardAnnotationDrafts
            | ExitOutcome::BlockedLibrarySwitch => {}
        }
        cx.notify();
    }

    /// 用户触发的应用退出（macOS ⌘Q 及未来菜单绑定）。
    pub(crate) fn request_app_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.request_exit_outcome(ExitIntent::QuitApp, ExitTrigger::User, window, cx) {
            ExitOutcome::AllowedNow => {
                self.finalize_app_quit_cleanup();
                crate::platform::quit_guard::request_app_terminate(cx);
            }
            ExitOutcome::Waiting
            | ExitOutcome::BlockedUnsavedDrafts
            | ExitOutcome::ConfirmDiscardAnnotationDrafts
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
            ExitOutcome::BlockedUnsavedDrafts
            | ExitOutcome::ConfirmDiscardAnnotationDrafts
            | ExitOutcome::BlockedLibrarySwitch => PlatformTerminateDecision::Cancel,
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
        #[cfg(not(target_family = "wasm"))]
        crate::crash_report::end_session(&crate::logging::log_dir());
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
    /// 批注草稿退出确认层：默认聚焦安全项「返回保存」，锁住背景直到用户明确选择。
    pub(crate) fn open_exit_draft_guard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_transient_overlays();
        self.exit.set_draft_guard_confirm_focus(false);
        self.exit_draft_return_focus.focus(window, cx);
        cx.notify();
    }

    /// 「返回保存」/点击遮罩：关闭确认层，保留草稿并把焦点还给编辑框或主网格。
    pub(crate) fn cancel_exit_draft_guard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.exit.cancel_draft_guard().is_none() {
            return;
        }
        self.restore_focus_after_draft_guard(window, cx);
        cx.notify();
    }

    /// 「放弃草稿并退出」：仅确认放弃才清空未提交批注草稿并重走统一退出闸门。
    pub(crate) fn confirm_exit_draft_guard_discard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(_intent) = self.exit.take_draft_guard_discard() else {
            return;
        };
        self.annotation_drafts.clear_all();
        if let Some(clip) = &mut self.clip_reader {
            clip.hl_note_cancel = true;
            clip.editing_hl = None;
            clip.peek_hl_id = None;
        }
        self.sync_clip_highlights(cx);
        // 仍保留 retry_intent；重走统一闸门继续处理下载/媒体队列等其余保护。
        self.retry_exit_from_notice(window, cx);
        cx.notify();
    }

    /// 批注草稿退出确认层的按键统一入口：Esc/默认回车=返回保存，Tab 仅在两项间切换。
    pub(crate) fn handle_exit_draft_guard_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.exit.draft_guard_open() {
            return;
        }
        let mods = ev.keystroke.modifiers;
        let raw_key = ev.keystroke.key.as_str();
        let key = if mods.shift && raw_key == "tab" {
            "shift-tab"
        } else {
            raw_key
        };
        let has_modifier = mods.control || mods.platform || mods.alt;
        match exit_draft_guard_key_action(
            key,
            ev.is_held,
            has_modifier,
            self.exit.draft_guard_confirm_focused(),
        ) {
            ExitDraftGuardKeyAction::Ignore => {}
            ExitDraftGuardKeyAction::ReturnToSave => self.cancel_exit_draft_guard(window, cx),
            ExitDraftGuardKeyAction::ToggleFocus => {
                self.exit.toggle_draft_guard_confirm_focus();
                if self.exit.draft_guard_confirm_focused() {
                    self.exit_draft_discard_focus.focus(window, cx);
                } else {
                    self.exit_draft_return_focus.focus(window, cx);
                }
                cx.notify();
            }
            ExitDraftGuardKeyAction::DiscardAndExit => {
                self.confirm_exit_draft_guard_discard(window, cx)
            }
        }
    }

    fn restore_focus_after_draft_guard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, input, _)) = self
            .clip_reader
            .as_ref()
            .and_then(|clip| clip.editing_hl.as_ref())
        {
            let handle = input.read(cx).focus_handle(cx);
            handle.focus(window, cx);
        } else {
            self.grid_focus.focus(window, cx);
        }
    }
}

/// 仅系统正常终止会话需要回复 AppKit：完成回复 YES、失败/取消回复 NO。/// 仅系统正常终止会话需要回复 AppKit：完成回复 YES、失败/取消回复 NO。
pub(crate) fn termination_reply_for(trigger: ExitTrigger, allow: bool) -> Option<bool> {
    (trigger == ExitTrigger::PlatformTermination).then_some(allow)
}

#[cfg(not(target_family = "wasm"))]
pub(crate) use crate::app::exit_shortcut::intercept_app_quit_keystroke;
pub(crate) use crate::app::exit_shortcut::is_app_quit_shortcut;
