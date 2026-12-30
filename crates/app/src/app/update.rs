//! Update coordination for the main window.

use crate::*;

/// 检查更新前闸门分类（纯状态，跨平台单测覆盖；手动点击绝不静默吞掉）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpdateCheckGate {
    Proceed,
    /// 开发版不参与应用内更新。
    DevDisabled,
    /// 已在检查 / 下载 / 校验 / 安装中。
    AlreadyBusy,
    /// 正在退出（有退出等待会话）。
    ExitPending,
    /// 正在安装更新或等待重启。
    RestartActive,
}

pub(crate) fn update_check_gate(
    dev: bool,
    status_busy: bool,
    exit_pending: bool,
    restart_active: bool,
) -> UpdateCheckGate {
    if dev {
        UpdateCheckGate::DevDisabled
    } else if status_busy {
        UpdateCheckGate::AlreadyBusy
    } else if exit_pending {
        UpdateCheckGate::ExitPending
    } else if restart_active {
        UpdateCheckGate::RestartActive
    } else {
        UpdateCheckGate::Proceed
    }
}

/// 手动检查被闸门拦下时的可见反馈文案；`None` 表示继续发起真实更新检查。
pub(crate) fn manual_update_check_notice(gate: UpdateCheckGate) -> Option<&'static str> {
    match gate {
        UpdateCheckGate::Proceed => None,
        UpdateCheckGate::DevDisabled => Some(crate::edition::DEV_UPDATE_DISABLED),
        UpdateCheckGate::AlreadyBusy => Some("正在检查或更新中，请稍候…"),
        UpdateCheckGate::ExitPending => Some("正在退出，已暂停检查更新"),
        UpdateCheckGate::RestartActive => Some("正在安装更新，请稍候…"),
    }
}

/// 更新检查触发来源：设置页手动检查保持原样；原生菜单检查使用跨页面轻提示/结果弹窗。
#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UpdateCheckOrigin {
    Automatic,
    SettingsManual,
    Menu,
}

#[cfg(not(target_family = "wasm"))]
impl UpdateCheckOrigin {
    pub(crate) fn manual(self) -> bool {
        !matches!(self, Self::Automatic)
    }

    pub(crate) fn from_menu(self) -> bool {
        matches!(self, Self::Menu)
    }
}

/// 菜单结果弹窗「重试」按钮的纯分支决策（跨平台单测覆盖；实际复用安装包仍需文件存在）。
#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MenuRetryAction {
    /// 安装失败且已校验安装包仍在：复用安装包回到就绪态。
    ReuseInstaller,
    /// 安装失败但安装包已被清理：强制重新检查并下载。
    ForceRedownload,
    /// 普通检查失败：重新检查即可。
    Recheck,
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn menu_retry_action(
    state: &update::State,
    installer_exists: bool,
) -> Option<MenuRetryAction> {
    match state {
        update::State::InstallFailed { .. } if installer_exists => {
            Some(MenuRetryAction::ReuseInstaller)
        }
        update::State::InstallFailed { .. } => Some(MenuRetryAction::ForceRedownload),
        update::State::Failed(_) => Some(MenuRetryAction::Recheck),
        _ => None,
    }
}

impl AppView {
    /// 原生菜单「检查更新…」：直接发起检查并复用轻提示/结果弹窗，绝不打开设置页。
    pub(crate) fn check_updates_from_menu(&mut self, cx: &mut Context<Self>) {
        #[cfg(target_family = "wasm")]
        {
            self.check_updates(true, false, cx);
        }
        #[cfg(not(target_family = "wasm"))]
        {
            self.run_update_check(UpdateCheckOrigin::Menu, false, cx);
        }
    }

    /// 菜单检查完成后的可见反馈：轻提示（检查中/已是最新）或统一结果模态弹窗；
    /// 不改页面/选区/滚动/搜索/设置页签，也不自动下载或安装。
    pub(crate) fn show_menu_update_feedback(&mut self, cx: &mut Context<Self>) {
        self.updates.menu_feedback_pending = false;
        let Some(feedback) = update::menu_update_feedback(&self.updates.status) else {
            cx.notify();
            return;
        };
        match feedback {
            update::MenuUpdateFeedback::Toast(text) => {
                self.close_update_dialog_without_window();
                self.show_notice(text);
            }
            update::MenuUpdateFeedback::Dialog(model) => {
                // 检查中的轻提示已被结果弹窗取代，避免旧提示与弹窗短暂并存。
                if self
                    .notices
                    .toast
                    .as_ref()
                    .is_some_and(|t| t.text == crate::i18n::t("正在检查更新…"))
                {
                    self.notices.toast = None;
                }
                self.open_update_dialog(model, cx);
            }
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 菜单结果弹窗里的「重试」：失败检查重新走菜单检查；安装失败优先复用安装包，
    /// 安装包已清理时保持既有「重试安装」强制续下语义。
    pub(crate) fn retry_update_from_menu(&mut self, cx: &mut Context<Self>) {
        #[cfg(not(target_family = "wasm"))]
        {
            let installer_exists = matches!(
                &self.updates.status,
                update::State::InstallFailed { path, .. } if path.is_file()
            );
            match menu_retry_action(&self.updates.status, installer_exists) {
                Some(MenuRetryAction::ReuseInstaller) => {
                    self.retry_update_install(cx);
                    self.show_menu_update_feedback(cx);
                }
                Some(MenuRetryAction::ForceRedownload) => {
                    self.updates.close_failure_details();
                    self.run_update_check(UpdateCheckOrigin::Menu, true, cx);
                }
                Some(MenuRetryAction::Recheck) => {
                    self.updates.close_failure_details();
                    self.run_update_check(UpdateCheckOrigin::Menu, false, cx);
                }
                None => {}
            }
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = cx;
            self.check_updates(true, false, cx);
        }
    }

    /// 启动时静默检查一次新版本（仅在软件内温和提醒，绝不静默下载或安装）：
    /// 开发版永远跳过；性能基准模式 / 10 分钟防抖未到期也跳过。
    pub fn schedule_auto_update_check(&mut self, cx: &mut Context<Self>) {
        if self.perf_on
            || update::perf_mode()
            || crate::edition::current().is_dev()
            || !self.settings.auto_check_updates
        {
            return;
        }
        // 安装进行中 / 即将重启时跳过自动检查；失败与已下载状态仍会定期检查，
        // 发现新版本绝不自动下载，同版本已下好状态由 `check_updates` 原样保留。
        if self.update_restart.is_active()
            || matches!(
                self.updates.status,
                update::State::Installing { .. } | update::State::Restarting { .. }
            )
        {
            return;
        }
        if !update::auto_check_due(self.settings.update_checked_at) {
            return;
        }
        self.check_updates(false, false, cx);
    }

    /// 网页演示不连更新服务器：手动检查给出明确提示，自动检查静默忽略。
    #[cfg(target_family = "wasm")]
    pub fn check_updates(&mut self, manual: bool, _force_download: bool, cx: &mut Context<Self>) {
        self.updates.status = if manual {
            update::State::Failed(crate::i18n::t("网页演示版不检查更新").to_string())
        } else {
            update::State::Idle
        };
        cx.notify();
    }

    /// 设置页手动检查 / 自动检查入口：保持既有语义（设置页内联状态展示）。
    #[cfg(not(target_family = "wasm"))]
    pub fn check_updates(&mut self, manual: bool, force_download: bool, cx: &mut Context<Self>) {
        let origin = if manual {
            UpdateCheckOrigin::SettingsManual
        } else {
            UpdateCheckOrigin::Automatic
        };
        self.run_update_check(origin, force_download, cx);
    }

    /// 后台检查更新。`manual` 为 true 时失败原因会显示在设置页，否则静默降级。
    /// `force_download` 供「重试安装」使用：安装包已被清理时强制重新下载。
    #[cfg(not(target_family = "wasm"))]
    fn run_update_check(
        &mut self,
        origin: UpdateCheckOrigin,
        force_download: bool,
        cx: &mut Context<Self>,
    ) {
        let manual = origin.manual();
        let menu = origin.from_menu();
        if menu {
            // 新一轮菜单检查开始：旧结果弹窗不得与新状态并存，但保留外层上下文焦点。
            self.close_update_dialog_without_window();
        }
        let gate = update_check_gate(
            crate::edition::current().is_dev(),
            self.updates.status.is_busy(),
            self.exit.has_pending(),
            self.update_restart.is_active(),
        );
        if gate != UpdateCheckGate::Proceed {
            // 已有检查在途（如重开主窗触发的自动检查）：菜单这次点击等它完成后再补上反馈。
            if menu
                && matches!(self.updates.status, update::State::Checking)
                && !self.exit.has_pending()
                && !self.update_restart.is_active()
            {
                self.updates.menu_feedback_pending = true;
                self.show_notice(crate::i18n::t("正在检查更新…").to_string());
                cx.notify();
                return;
            }
            // 自动检查保持安静；用户手动点击（含原生菜单）必须给出可见反馈，绝不静默返回。
            if manual {
                if let Some(notice) = manual_update_check_notice(gate) {
                    self.show_notice(crate::i18n::t(notice).to_string());
                }
                cx.notify();
            }
            return;
        }
        if menu {
            self.updates.menu_feedback_pending = true;
            let update::MenuUpdateFeedback::Toast(text) = update::menu_update_started_feedback()
            else {
                unreachable!("menu update started feedback is a toast")
            };
            self.show_notice(text);
        }
        let Some(target) = update::Target::current() else {
            // 自动检查遇到不支持的平台保持 Idle，不打扰；仅手动检查给出原因。
            if manual {
                self.updates.status = update::State::Failed(crate::i18n::t("当前平台暂不支持应用内更新").into());
                if menu {
                    self.show_menu_update_feedback(cx);
                }
                cx.notify();
            }
            return;
        };
        // 捕获「上次失败 / 待手动安装 / 已就绪待重启」的版本与状态：自动检查遇到同一
        // 版本时不再下载，手动检查 / 重试不受限制。内存状态被临时覆盖时以落盘记录兜底。
        let blocked = match &self.updates.status {
            state @ (update::State::InstallFailed { version, .. }
            | update::State::Ready { version, .. }
            | update::State::Staged { version, .. }) => {
                Some((version.clone(), state.clone()))
            }
            _ => {
                let persisted = update_install::load_install_state();
                if let Some(failed) = persisted.failed {
                    let state = update::State::InstallFailed {
                        version: failed.version.clone(),
                        path: failed.installer,
                        message: failed.reason,
                    };
                    Some((failed.version, state))
                } else {
                    persisted.ready.and_then(|ready| {
                        // 与启动恢复共用同一判定：可自动安装形态一律恢复为
                        // 已就绪待确认安装，便携/非安装版才退回手动打开安装包。
                        let can_auto = update_install::plan_is_auto_install(
                            &update_install::plan_for_current_exe(&ready.installer),
                        );
                        let state = update_install::state_from_persisted_ready(
                            &ready,
                            ready.installer.is_file(),
                            can_auto,
                        )?;
                        Some((ready.version, state))
                    })
                }
            }
        };
        self.updates.status = update::State::Checking;
        self.settings.update_checked_at = Some(update::now_secs());
        self.save_preferences();
        cx.notify();

        let (primary_api, fallback_api) = update::api_urls();
        let current = env!("CARGO_PKG_VERSION").to_string();
        // 发现新版本只在软件内温和提醒；下载与安装必须由用户点击才触发。
        // 仅用户显式「重试安装」且安装包已被清理时（force_download）才自动续下。
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(update::check_with_fallback(
                &primary_api,
                &fallback_api,
                &current,
                target,
            ));
        });
        cx.spawn(async move |this, cx| {
            let Ok(result) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Some(offer)) => {
                        let blocked_state = blocked.as_ref().map(|(_, state)| state);
                        let installer_exists = blocked_state
                            .and_then(update::state_installer_path)
                            .is_some_and(|path| path.is_file());
                        // 同版本已下好/安装失败且安装包还在：手动或自动检查都保留原状态，
                        // 绝不冲掉已校验安装包迫使重下整包。
                        if let Some(preserved) = update::preserve_same_version_state(
                            blocked_state,
                            &offer.version,
                            force_download,
                            installer_exists,
                        ) {
                            this.updates.status = preserved;
                        } else {
                            // 新版本或安装包已失效：旧记录作废；发现新版本绝不自动后台下载，
                            // 仅显式「重试」才立刻续下。
                            update_install::clear_install_state();
                            this.updates.failure_detail_open = false;
                            this.updates.status = update::State::Available(offer);
                            if update::auto_download_on_offer(force_download) {
                                this.download_update(cx);
                            }
                        }
                    }
                    Ok(None) => {
                        // 已是最新（含手动装过更新版本）：旧记录不再有效。
                        update_install::clear_install_state();
                        this.updates.failure_detail_open = false;
                        this.updates.status = update::State::Current;
                    }
                    Err(e) => {
                        if manual || this.updates.menu_feedback_pending {
                            this.updates.on_failure(update::State::Failed(e));
                        } else {
                            this.updates.status = blocked
                                .as_ref()
                                .map(|(_, state)| state.clone())
                                .unwrap_or(update::State::Idle);
                        }
                    }
                }
                if this.updates.menu_feedback_pending {
                    this.show_menu_update_feedback(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 网页演示没有本地安装包可重试安装。
    #[cfg(target_family = "wasm")]
    pub fn retry_update_install(&mut self, _cx: &mut Context<Self>) {}

    /// 设置页「重试安装」：优先复用已下载并校验过的安装包并回到就绪态；
    /// 安装包已被清理时强制重新检查下载。
    #[cfg(not(target_family = "wasm"))]
    pub fn retry_update_install(&mut self, cx: &mut Context<Self>) {
        let Some((version, path)) = (match &self.updates.status {
            update::State::InstallFailed { version, path, .. } => {
                Some((version.clone(), path.clone()))
            }
            _ => None,
        }) else {
            return;
        };
        self.updates.close_failure_details();
        if path.is_file() {
            let plan = update_install::plan_for_current_exe(&path);
            let can_auto = update_install::plan_is_auto_install(&plan);
            if let update_install::AutoInstallPlan::Unsupported(reason) = plan {
                self.show_notice(reason);
            }
            update_install::record_ready_install(&version, &path);
            let state = update_install::restored_ready_state(version, path, can_auto);
            self.updates.on_download_verified(state);
            cx.notify();
        } else {
            // 安装包被系统清理：重新走检查 + 下载（同版本也强制下载）。
            self.check_updates(true, true, cx);
        }
    }

    /// 失败浮卡 / 设置页「重试」统一入口：下载失败重新检查并续下，
    /// 安装失败复用已校验安装包并再次弹出确认轻卡。
    pub fn retry_update_failure(&mut self, cx: &mut Context<Self>) {
        match &self.updates.status {
            update::State::InstallFailed { .. } => self.retry_update_install(cx),
            update::State::Failed(_) => {
                self.updates.close_failure_details();
                self.check_updates(true, true, cx);
            }
            _ => {}
        }
    }

    /// 网页演示没有安装包下载。
    #[cfg(target_family = "wasm")]
    pub fn download_update(&mut self, _cx: &mut Context<Self>) {}

    /// 后台下载安装包并核对完整性；进度事件实时回传 20px 进度环。
    /// 下载中可随时取消（保留断点），校验通过后弹出安装确认轻卡，绝不自动重启。
    #[cfg(not(target_family = "wasm"))]
    pub fn download_update(&mut self, cx: &mut Context<Self>) {
        let Some(offer) = update::downloadable_offer(&self.updates.status) else {
            return;
        };
        let cancel = update::CancelFlag::new();
        self.updates.cancel = Some(cancel.clone());
        self.updates.download_gen = self.updates.download_gen.wrapping_add(1);
        let download_gen = self.updates.download_gen;
        self.updates.start_download(update::State::Downloading {
            offer: offer.clone(),
            received: 0,
            total: offer.asset.size,
        });
        cx.notify();
        let dir = update::download_dir();
        let job = offer.clone();
        let (tx, rx) = async_channel::unbounded::<UpdateDownloadMsg>();
        std::thread::spawn(move || {
            let result = update::download_with_progress(&job, &dir, &cancel, &mut |event| {
                let _ = tx.send_blocking(UpdateDownloadMsg::Event(event));
            });
            let _ = tx.send_blocking(UpdateDownloadMsg::Done(result));
        });
        cx.spawn(async move |this, cx| {
            while let Ok(msg) = rx.recv().await {
                let mut finished = false;
                let _ = this.update(cx, |this, cx| match msg {
                    UpdateDownloadMsg::Event(event) => {
                        if this.updates.download_gen == download_gen {
                            this.apply_download_event(event, cx);
                        }
                    }
                    UpdateDownloadMsg::Done(result) => {
                        finished = true;
                        // 用户取消后可能立刻重新开始下载：旧线程的迟到结果直接丢弃。
                        if this.updates.download_gen == download_gen {
                            this.finish_download(offer.clone(), result, cx);
                        }
                    }
                });
                if finished {
                    break;
                }
            }
        })
        .detach();
    }

    /// 取消下载：置旗标，后台线程在下一个分片边界停止，`.part` 保留供续传。
    pub fn cancel_update_download(&mut self, cx: &mut Context<Self>) {
        if let Some(cancel) = &self.updates.cancel {
            cancel.cancel();
        }
        // 推进代际：本次下载线程的迟到事件与结果不再回写界面。
        self.updates.download_gen = self.updates.download_gen.wrapping_add(1);
        let cancelled = match &self.updates.status {
            update::State::Downloading { offer, .. } | update::State::Verifying { offer } => {
                Some(update::State::Available(offer.clone()))
            }
            _ => None,
        };
        if let Some(state) = cancelled {
            self.updates.start_download(state);
        }
        self.updates.cancel = None;
        self.show_notice(crate::i18n::t("已暂停下载，下次点「更新」会从断点继续").into());
        cx.notify();
    }

    /// 把下载线程的进度事件映射进界面状态（下载中 / 校验中）。
    pub(crate) fn apply_download_event(&mut self, event: update::DownloadEvent, cx: &mut Context<Self>) {
        match event {
            update::DownloadEvent::Progress { received, total } => {
                if let update::State::Downloading { offer, .. } = &self.updates.status {
                    self.updates.status = update::State::Downloading {
                        offer: offer.clone(),
                        received,
                        total: total.or(offer.asset.size),
                    };
                    cx.notify();
                }
            }
            update::DownloadEvent::Verifying => {
                if let update::State::Downloading { offer, .. } = &self.updates.status {
                    self.updates.status = update::State::Verifying {
                        offer: offer.clone(),
                    };
                    cx.notify();
                }
            }
        }
    }

    /// 下载结束：失败给「重试 / 打开手动下载」的人话卡片；成功进入「已就绪」，
    /// 只温柔提醒「重启即可更新」，绝不自动强退。
    pub(crate) fn finish_download(
        &mut self,
        offer: update::Offer,
        result: std::result::Result<PathBuf, update::DownloadFailure>,
        cx: &mut Context<Self>,
    ) {
        self.updates.cancel = None;
        match result {
            Ok(path) => self.mark_update_ready(offer.version, path, cx),
            Err(failure) => {
                if failure.message.contains(crate::i18n::t(update::CANCELLED)) {
                    // 用户动作本身已完成（状态已回到「可更新」），不弹失败。
                    cx.notify();
                    return;
                }
                self.updates.on_failure(update::State::Failed(failure.message));
                if self.window_controls.settings_tab
                    != Some(crate::ui::settings_modal::SettingsTab::About)
                {
                    self.show_notice(
                        crate::i18n::t("更新下载失败，请点击更新圆徽查看原因并重试").to_string(),
                    );
                }
                cx.notify();
            }
        }
    }

    /// 校验通过：能自动安装的进入「已就绪待重启」，便携/非安装版退回手动打开安装包；
    /// 只更新 20px 圆徽与关于页状态，绝不弹出右下角卡片或自动强退。
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn mark_update_ready(&mut self, version: String, path: PathBuf, cx: &mut Context<Self>) {
        let plan = update_install::plan_for_current_exe(&path);
        let can_auto = update_install::plan_is_auto_install(&plan);
        if let update_install::AutoInstallPlan::Unsupported(reason) = plan {
            self.show_notice(reason);
        }
        // 落盘「已就绪」：即使这次没重启，下次启动仍能恢复，不必重新下载。
        update_install::record_ready_install(&version, &path);
        let state = update_install::restored_ready_state(version, path, can_auto);
        self.updates.on_download_verified(state);
        cx.notify();
    }

    #[cfg(target_family = "wasm")]
    pub(crate) fn mark_update_ready(&mut self, version: String, path: PathBuf, cx: &mut Context<Self>) {
        let _ = (version, path, cx);
    }

    /// 圆徽就绪态（便携 / 非安装版）：点击直接打开已校验安装包。
    pub fn open_ready_installer(&mut self, cx: &mut Context<Self>) {
        let path = match &self.updates.status {
            update::State::Ready { path, .. } => path.clone(),
            _ => return,
        };
        if !update::open_installer(&path) {
            self.show_notice(
                crate::i18n::t("无法打开更新包，请打开安装包位置手动完成更新").to_string(),
            );
        }
        cx.notify();
    }

    /// 点击红色失败圆徽：直接跳到设置-关于页并展开失败原因与技术详情。
    pub fn open_update_failure_in_settings(&mut self, cx: &mut Context<Self>) {
        if self.updates.open_failure_details() {
            self.open_settings(crate::ui::settings_modal::SettingsTab::About, cx);
        }
        cx.notify();
    }

}
