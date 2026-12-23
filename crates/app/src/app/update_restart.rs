//! 更新安装/重启的退出门禁与副作用编排。
//!
//! 安装助手、换包与拉起新版都是不可撤销的副作用：必须先通过统一退出协调器的
//! 草稿检查、已提交保存队列排空与下载保护，取消/超时/阻塞时不得触碰更新管线。

use crate::app::exit_guard::{ExitIntent, ExitOutcome, ExitTrigger};
use crate::platform::quit_guard::PlatformTerminateDecision;
use crate::*;

/// 用户已确认重启更新的目标安装包。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StagedUpdate {
    pub version: String,
    pub path: PathBuf,
}

/// 更新重启状态：安装/重启授权一旦发出便不可撤回，重复请求不得再启动一次。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum UpdateRestartPhase {
    #[default]
    Idle,
    /// 退出保护等待中：尚无任何安装/重启副作用。
    Pending,
    /// 安装许可已消费（Windows 助手或 macOS 换包）。
    Installing,
    /// 安装成功并已授权启动新版/拉起助手，等待最终退出。
    Relaunching,
    /// 最终退出已认领，只允许执行一次。
    Quitting,
}

#[derive(Debug, Default)]
pub(crate) struct UpdateRestartFlow {
    update: Option<StagedUpdate>,
    phase: UpdateRestartPhase,
}

impl UpdateRestartFlow {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn phase(&self) -> UpdateRestartPhase {
        self.phase
    }

    pub(crate) fn staged(&self) -> Option<&StagedUpdate> {
        self.update.as_ref()
    }

    pub(crate) fn is_active(&self) -> bool {
        self.phase != UpdateRestartPhase::Idle
    }

    pub(crate) fn is_launching(&self) -> bool {
        matches!(
            self.phase,
            UpdateRestartPhase::Installing
                | UpdateRestartPhase::Relaunching
                | UpdateRestartPhase::Quitting
        )
    }

    pub(crate) fn is_relaunching(&self) -> bool {
        self.phase == UpdateRestartPhase::Relaunching
    }

    /// 安装/重启准备阶段：关窗与退出需给出可见提示；`Quitting` 由退出看门狗兜底。
    pub(crate) fn is_installing_or_relaunching(&self) -> bool {
        matches!(
            self.phase,
            UpdateRestartPhase::Installing | UpdateRestartPhase::Relaunching
        )
    }

    /// 登记/更新待执行的重启更新；已进入安装或退出阶段时幂等拒绝。
    pub(crate) fn request(&mut self, update: StagedUpdate) -> bool {
        if self.is_launching() {
            return false;
        }
        self.update = Some(update);
        if self.phase == UpdateRestartPhase::Idle {
            self.phase = UpdateRestartPhase::Pending;
        }
        true
    }

    /// 只有在全部退出保护放行后才发放一次安装许可。
    pub(crate) fn take_install_authorization(&mut self) -> Option<StagedUpdate> {
        if self.phase != UpdateRestartPhase::Pending {
            return None;
        }
        let update = self.update.clone()?;
        self.phase = UpdateRestartPhase::Installing;
        Some(update)
    }

    /// 安装发起失败：恢复空闲可重试，不留下半启动状态。
    pub(crate) fn install_failed(&mut self) {
        self.update = None;
        self.phase = UpdateRestartPhase::Idle;
    }

    /// 安装成功：发放一次进入重启/退出阶段的许可。
    pub(crate) fn install_succeeded(&mut self) -> Option<StagedUpdate> {
        if self.phase != UpdateRestartPhase::Installing {
            return None;
        }
        self.phase = UpdateRestartPhase::Relaunching;
        self.update.clone()
    }

    pub(crate) fn relaunch_failed(&mut self) {
        self.update = None;
        self.phase = UpdateRestartPhase::Idle;
    }

    /// 最终退出只允许认领一次。
    pub(crate) fn quit_authorized(&mut self) -> bool {
        if self.phase != UpdateRestartPhase::Relaunching {
            return false;
        }
        self.phase = UpdateRestartPhase::Quitting;
        true
    }

    /// 用户在下载保护弹窗明确取消退出：尚未启动安装时清掉待执行请求。
    pub(crate) fn cancel_pending(&mut self) {
        if self.phase == UpdateRestartPhase::Pending {
            self.update = None;
            self.phase = UpdateRestartPhase::Idle;
        }
    }
}

impl AppView {
    #[cfg(not(target_family = "wasm"))]
    fn staged_update_from_status(&self) -> Option<StagedUpdate> {
        match &self.updates.status {
            update::State::Staged { version, path } => Some(StagedUpdate {
                version: version.clone(),
                path: path.clone(),
            }),
            _ => None,
        }
    }

    /// 用户点「立即重启更新」：先走统一退出门禁，放行前绝不启动安装或重启。
    pub fn restart_update_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(not(target_family = "wasm"))]
        {
            let Some(update) = self.staged_update_from_status() else {
                return;
            };
            self.request_staged_update_restart(update, window, cx);
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = (window, cx);
        }
    }

    pub(crate) fn retry_update_restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(not(target_family = "wasm"))]
        {
            if self.update_restart.is_launching() {
                return;
            }
            let update = if let Some(update) = self.update_restart.staged().cloned() {
                update
            } else if let Some(update) = self.staged_update_from_status() {
                update
            } else {
                return;
            };
            self.request_staged_update_restart(update, window, cx);
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = (window, cx);
        }
    }

    #[cfg(not(target_family = "wasm"))]
    fn request_staged_update_restart(
        &mut self,
        update: StagedUpdate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.update_restart.request(update) {
            return;
        }
        // 先同步编辑框并完整通过退出保护，只有 AllowedNow 才可立即启动安装。
        match self.request_exit_outcome(
            ExitIntent::RestartForUpdate,
            ExitTrigger::User,
            window,
            cx,
        ) {
            ExitOutcome::AllowedNow => self.start_authorized_update_restart(cx),
            ExitOutcome::Waiting
            | ExitOutcome::BlockedUnsavedDrafts
            | ExitOutcome::ConfirmDiscardAnnotationDrafts
            | ExitOutcome::BlockedLibrarySwitch => {}
        }
        cx.notify();
    }

    #[cfg(target_family = "wasm")]
    pub(crate) fn start_authorized_update_restart(&mut self, _cx: &mut Context<Self>) {}

    /// 统一退出门禁放行后唯一入口：安装与重启副作用从这里开始，且至多一次。
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn start_authorized_update_restart(&mut self, cx: &mut Context<Self>) {
        let Some(update) = self.update_restart.take_install_authorization() else {
            // 没有可执行目标时也绝不留下待回复的系统终止会话。
            let _ = self.reply_platform_if_pending(false);
            return;
        };
        let plan = update_install::plan_for_current_exe(&update.path);
        match plan {
            update_install::AutoInstallPlan::WindowsInstaller => {
                match update_install::start_windows_install(&update.version, &update.path) {
                    Ok(()) => {
                        update_install::clear_install_state();
                        self.updates.spin_epoch = web_time::Instant::now();
                        self.updates.status = update::State::Installing {
                            version: update.version.clone(),
                            path: update.path.clone(),
                        };
                        if self.update_restart.install_succeeded().is_none() {
                            return;
                        }
                        cx.notify();
                        self.schedule_update_restart_quit(cx);
                    }
                    Err(message) => self.update_restart_install_failed(&update, message, cx),
                }
            }
            update_install::AutoInstallPlan::MacDmg => {
                match update_install::start_mac_install(&update.version, &update.path) {
                    Ok(plan) => {
                        update_install::clear_install_state();
                        let app_bundle = plan.app_bundle.clone();
                        let ui_update = update.clone();
                        self.updates.spin_epoch = web_time::Instant::now();
                        self.updates.status = update::State::Installing {
                            version: update.version.clone(),
                            path: update.path.clone(),
                        };
                        cx.notify();
                        let (tx, rx) = async_channel::bounded(1);
                        std::thread::spawn(move || {
                            let _ = tx.send_blocking(update_install::run_mac_install(&plan));
                        });
                        cx.spawn(async move |this, cx| {
                            let result = match rx.recv().await {
                                Ok(result) => result,
                                Err(_) => Err(crate::i18n::t(
                                    "更新安装线程异常结束，请重试",
                                )
                                .to_string()),
                            };
                            let _ = this.update(cx, |this, cx| match result {
                                Ok(()) => {
                                    let Some(installed) =
                                        this.update_restart.install_succeeded()
                                    else {
                                        return;
                                    };
                                    match update_install::spawn_mac_relaunch(
                                        &app_bundle,
                                        std::process::id(),
                                    ) {
                                        Ok(()) => {
                                            this.updates.status = update::State::Restarting {
                                                version: installed.version.clone(),
                                            };
                                            cx.notify();
                                            this.schedule_update_restart_quit(cx);
                                        }
                                        Err(message) => {
                                            this.update_restart_relaunch_failed(
                                                &installed, message, cx,
                                            );
                                        }
                                    }
                                }
                                Err(message) => {
                                    this.update_restart_install_failed(&ui_update, message, cx);
                                }
                            });
                        })
                        .detach();
                    }
                    Err(message) => self.update_restart_install_failed(&update, message, cx),
                }
            }
            update_install::AutoInstallPlan::Unsupported(reason) => {
                self.update_restart.install_failed();
                let _ = self.reply_platform_if_pending(false);
                update_install::record_ready_install(&update.version, &update.path);
                let state =
                    update_install::restored_ready_state(update.version, update.path, false);
                self.updates.on_download_verified(state);
                self.show_notice(reason);
                cx.notify();
            }
        }
    }

    #[cfg(not(target_family = "wasm"))]
    fn update_restart_install_failed(
        &mut self,
        update: &StagedUpdate,
        message: String,
        cx: &mut Context<Self>,
    ) {
        self.update_restart.install_failed();
        self.notices
            .remove_card(crate::app::exit_guard::EXIT_NOTICE_KEY);
        let _ = self.reply_platform_if_pending(false);
        update_install::clear_pending();
        update_install::record_install_failure(&update.version, &update.path, &message);
        self.updates.on_failure(update::State::InstallFailed {
            version: update.version.clone(),
            path: update.path.clone(),
            message,
        });
        cx.notify();
    }

    #[cfg(not(target_family = "wasm"))]
    fn update_restart_relaunch_failed(
        &mut self,
        update: &StagedUpdate,
        message: String,
        cx: &mut Context<Self>,
    ) {
        self.update_restart.relaunch_failed();
        self.notices
            .remove_card(crate::app::exit_guard::EXIT_NOTICE_KEY);
        let _ = self.reply_platform_if_pending(false);
        update_install::record_install_failure(&update.version, &update.path, &message);
        self.updates.on_failure(update::State::InstallFailed {
            version: update.version.clone(),
            path: update.path.clone(),
            message,
        });
        cx.notify();
    }

    /// 展示「正在安装 → 即将重启」，到时通过统一提交出口退出；重复触发不会重复安装/重启。
    #[cfg(not(target_family = "wasm"))]
    fn schedule_update_restart_quit(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(900))
                .await;
            let restarting = this
                .update(cx, |this, cx| {
                    if !this.update_restart.is_relaunching() {
                        return false;
                    }
                    let version = this
                        .update_restart
                        .staged()
                        .map(|update| update.version.clone())
                        .unwrap_or_default();
                    this.updates.status = update::State::Restarting { version };
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if !restarting {
                return;
            }
            cx.background_executor()
                .timer(Duration::from_millis(700))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.update_restart.quit_authorized() {
                    this.finish_committed_app_quit(cx);
                }
            });
        })
        .detach();
    }

    /// 安装/重启已获授权后系统再次请求正常终止：等待安装收尾或直接放行提交退出。
    pub(crate) fn handle_update_restart_platform_termination(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<PlatformTerminateDecision> {
        match self.update_restart.phase() {
            UpdateRestartPhase::Installing => {
                self.exit.arm_platform_reply();
                crate::platform::shortcut_window::set_main_window_visible(window, cx, true, None);
                Some(PlatformTerminateDecision::Defer)
            }
            UpdateRestartPhase::Relaunching | UpdateRestartPhase::Quitting => {
                self.finalize_app_quit_cleanup();
                Some(PlatformTerminateDecision::Allow)
            }
            UpdateRestartPhase::Idle | UpdateRestartPhase::Pending => None,
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/exit_update_guard_tests.rs"]
mod exit_update_guard_tests;
