//! Update coordination for the main window.

use crate::*;

impl AppView {
    /// 启动时自动检查：开发版永远跳过；性能基准模式 / 关闭开关 / 10 分钟防抖未到期也跳过。
    pub fn schedule_auto_update_check(&mut self, cx: &mut Context<Self>) {
        if self.perf_on
            || update::perf_mode()
            || !crate::edition::current().auto_update_enabled(self.settings.auto_check_updates)
        {
            return;
        }
        // 安装进行中 / 即将重启时跳过自动检查；失败与待手动安装仍会定期检查，
        // 以便发现「更新版本」，但同版本由 `check_updates` 阻止自动下载。
        if matches!(
            self.updates.status,
            update::State::Installing { .. } | update::State::Restarting { .. }
        ) {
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
            update::State::Failed("网页演示版不检查更新".to_string())
        } else {
            update::State::Idle
        };
        cx.notify();
    }

    /// 后台检查更新。`manual` 为 true 时失败原因会显示在设置页，否则静默降级。
    /// `force_download` 供「重试安装」使用：安装包已被清理时强制重新下载。
    #[cfg(not(target_family = "wasm"))]
    pub fn check_updates(&mut self, manual: bool, force_download: bool, cx: &mut Context<Self>) {
        // 开发版不参与应用内更新：正式版安装包会覆盖本机开发版，也容易误报「有新版本」。
        if crate::edition::current().is_dev() {
            if manual {
                self.show_notice(crate::edition::DEV_UPDATE_DISABLED.into());
                cx.notify();
            }
            return;
        }
        if self.updates.status.is_busy() {
            return;
        }
        let Some(target) = update::Target::current() else {
            // 自动检查遇到不支持的平台保持 Idle，不打扰；仅手动检查给出原因。
            if manual {
                self.updates.status = update::State::Failed("当前平台暂不支持自动更新".into());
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
                    persisted.ready.map(|ready| {
                        let version = ready.version.clone();
                        let path = ready.installer.clone();
                        // 能自动安装的落盘记录恢复为「已就绪待重启」；便携/非安装版
                        // 仍是「打开安装包手动安装」。
                        let can_auto = std::env::current_exe()
                            .map(|exe| {
                                !matches!(
                                    update_install::plan_auto_install(&ready.installer, &exe),
                                    update_install::AutoInstallPlan::Unsupported(_)
                                )
                            })
                            .unwrap_or(false);
                        let state = if can_auto {
                            update::State::Staged { version, path }
                        } else {
                            update::State::Ready {
                                version,
                                path: ready.installer,
                            }
                        };
                        (ready.version, state)
                    })
                }
            }
        };
        self.updates.status = update::State::Checking;
        self.settings.update_checked_at = Some(update::now_secs());
        self.save_preferences();
        cx.notify();

        let api = update::api_url();
        let current = env!("CARGO_PKG_VERSION").to_string();
        // 开启「自动更新」时：发现新版直接后台下载 + 校验 + 静默安装，无需用户点击；
        // 关闭时只提示，胶囊右侧「更新」作为手动入口。
        let auto_download =
            crate::edition::current().auto_update_enabled(self.settings.auto_check_updates);
        let (tx, rx) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = tx.send_blocking(update::check(&api, &current, target));
        });
        cx.spawn(async move |this, cx| {
            let Ok(result) = rx.recv().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(Some(offer)) => {
                        let same_blocked =
                            blocked.as_ref().map(|(v, _)| v.as_str()) == Some(offer.version.as_str());
                        if !manual && same_blocked {
                            // 同一版本不再自动重试：保留失败 / 待手动安装状态原样展示。
                            this.updates.status = blocked
                                .as_ref()
                                .map(|(_, state)| state.clone())
                                .unwrap_or(update::State::Current);
                        } else {
                            // 新版本：旧记录失效，允许新的自动安装。
                            if !same_blocked {
                                update_install::clear_install_state();
                            }
                            let can_auto_install = std::env::current_exe()
                                .map(|exe| {
                                    !matches!(
                                        update_install::plan_auto_install(
                                            std::path::Path::new(&offer.asset.name),
                                            &exe
                                        ),
                                        update_install::AutoInstallPlan::Unsupported(_)
                                    )
                                })
                                .unwrap_or(false);
                            let download = force_download
                                || (auto_download
                                    && update::auto_download_allowed(
                                        can_auto_install,
                                        same_blocked,
                                        force_download,
                                    ));
                            this.updates.status = update::State::Available(offer);
                            if download {
                                this.download_update(cx);
                            }
                        }
                    }
                    Ok(None) => {
                        // 已是最新（含手动装过更新版本）：旧记录不再有效。
                        update_install::clear_install_state();
                        this.updates.status = update::State::Current;
                    }
                    Err(e) => {
                        this.updates.status = if manual {
                            update::State::Failed(e)
                        } else if let Some((_, state)) = blocked.clone() {
                            // 静默检查失败不要吞掉失败 / 待手动安装的展示。
                            state
                        } else {
                            update::State::Idle
                        };
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 设置页「重试安装」：优先复用已下载并校验过的安装包；包已被清理时强制重新检查下载。
    pub fn retry_update_install(&mut self, cx: &mut Context<Self>) {
        let Some((version, path)) = (match &self.updates.status {
            update::State::InstallFailed { version, path, .. } => {
                Some((version.clone(), path.clone()))
            }
            _ => None,
        }) else {
            return;
        };
        if path.is_file() {
            self.begin_auto_install(version, path, cx);
        } else {
            // 安装包被系统清理：重新走检查 + 下载（同版本也强制下载）。
            self.check_updates(true, true, cx);
        }
    }

    /// 网页演示没有安装包下载。
    #[cfg(target_family = "wasm")]
    pub fn download_update(&mut self, _cx: &mut Context<Self>) {}

    /// 后台下载安装包并核对完整性；进度事件实时回传侧栏胶囊。
    /// 下载中可随时取消（保留断点），校验通过后只进入「已就绪」，绝不自动重启。
    #[cfg(not(target_family = "wasm"))]
    pub fn download_update(&mut self, cx: &mut Context<Self>) {
        let update::State::Available(offer) = self.updates.status.clone() else {
            return;
        };
        let cancel = update::CancelFlag::new();
        self.updates.cancel = Some(cancel.clone());
        self.updates.download_gen = self.updates.download_gen.wrapping_add(1);
        let download_gen = self.updates.download_gen;
        self.updates.status = update::State::Downloading {
            offer: offer.clone(),
            received: 0,
            total: offer.asset.size,
        };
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
        if let update::State::Downloading { offer, .. } = &self.updates.status {
            let offer = offer.clone();
            self.updates.status = update::State::Available(offer);
        }
        self.updates.cancel = None;
        self.show_notice("已暂停下载，下次点「更新」会从断点继续".into());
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
                if failure.message.contains(update::CANCELLED) {
                    // 用户动作本身已完成（状态已回到「可更新」），不弹失败。
                    cx.notify();
                    return;
                }
                self.updates.status = update::State::Failed(failure.message);
                cx.notify();
            }
        }
    }

    /// 校验通过：能自动安装的进入「已就绪待重启」，便携/非安装版退回手动打开安装包。
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn mark_update_ready(&mut self, version: String, path: PathBuf, cx: &mut Context<Self>) {
        let current_exe = std::env::current_exe().ok();
        let plan = current_exe
            .map(|exe| update_install::plan_auto_install(&path, &exe))
            .unwrap_or_else(|| {
                update_install::AutoInstallPlan::Unsupported(
                    "无法定位当前可执行文件，请打开安装包位置手动完成安装".to_string(),
                )
            });
        match plan {
            update_install::AutoInstallPlan::Unsupported(reason) => {
                update_install::record_ready_install(&version, &path);
                self.show_notice(reason);
                self.updates.status = update::State::Ready { version, path };
            }
            _ => {
                // 落盘「已就绪」：即使这次没重启，下次启动仍能看到提醒，不必重新下载。
                update_install::record_ready_install(&version, &path);
                self.notify_important(
                    "update-ready",
                    "新版本已就绪",
                    format!(
                        "v{version} 已下载并通过校验。重启即可更新，你的本地储存库数据完全不受影响；也可以继续手头的事，想更新时再说。"
                    ),
                    false,
                    Some(ui::notifications::NoticeAction::OpenUpdates),
                );
                self.updates.status = update::State::Staged { version, path };
            }
        }
        cx.notify();
    }

    #[cfg(target_family = "wasm")]
    pub(crate) fn mark_update_ready(&mut self, version: String, path: PathBuf, cx: &mut Context<Self>) {
        let _ = (version, path, cx);
    }

    /// 用户点「立即重启更新」：确认后安装并重启（这是唯一会退出应用的更新路径）。
    pub fn restart_update_now(&mut self, cx: &mut Context<Self>) {
        let Some((version, path)) = (match &self.updates.status {
            update::State::Staged { version, path } => Some((version.clone(), path.clone())),
            _ => None,
        }) else {
            return;
        };
        self.notices.remove_card("update-ready");
        self.begin_auto_install(version, path, cx);
    }

    /// 网页演示没有安装包与更新助手：按钮保持可见但不做任何事。
    #[cfg(target_family = "wasm")]
    pub fn defer_update_to_quit(&mut self, cx: &mut Context<Self>) {
        let _ = cx;
    }

    /// 用户点「下次退出时更新」：记住这次选择，退出时（Windows）自动完成安装，
    /// 下次启动也会保留「已就绪」提醒；绝不打断当前使用。
    #[cfg(not(target_family = "wasm"))]
    pub fn defer_update_to_quit(&mut self, cx: &mut Context<Self>) {
        let Some((version, path)) = (match &self.updates.status {
            update::State::Staged { version, path } => Some((version.clone(), path.clone())),
            _ => None,
        }) else {
            return;
        };
        update_install::record_ready_install(&version, &path);
        self.updates.install_on_quit = Some((version.clone(), path));
        self.notices.remove_card("update-ready");
        self.show_notice(format!(
            "好的，v{version} 会尽量在你下次退出 Fullfold 时完成更新"
        ));
        cx.notify();
    }

    /// 退出应用时的更新兜底：只有用户明确选过「下次退出时更新」才执行。
    /// Windows 由独立的更新助手进程接管（旧进程退出后才替换文件）；
    /// macOS 不在这里换包（进程退出会中断替换），保留提醒到下次启动。
    pub fn run_deferred_update_on_quit(&mut self) {
        let Some((version, path)) = self.updates.install_on_quit.take() else {
            return;
        };
        #[cfg(target_os = "windows")]
        {
            if matches!(
                update_install::plan_auto_install(
                    &path,
                    &std::env::current_exe().unwrap_or_default()
                ),
                update_install::AutoInstallPlan::WindowsInstaller
            ) {
                let _ = update_install::start_windows_install(&version, &path);
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (version, path);
        }
    }

    /// 校验通过后自动安装：Windows 交给更新助手，macOS 在后台换包；便携 / 非安装版
    /// 退回「打开安装包位置」的手动兜底（设置页与胶囊都可点）。
    #[cfg(target_family = "wasm")]
    pub(crate) fn begin_auto_install(&mut self, version: String, path: PathBuf, cx: &mut Context<Self>) {
        let _ = (version, path, cx);
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn begin_auto_install(&mut self, version: String, path: PathBuf, cx: &mut Context<Self>) {
        let current_exe = std::env::current_exe().ok();
        let plan = current_exe
            .map(|exe| update_install::plan_auto_install(&path, &exe))
            .unwrap_or_else(|| {
                update_install::AutoInstallPlan::Unsupported(
                    "无法定位当前可执行文件，请打开安装包位置手动完成安装".to_string(),
                )
            });
        match plan {
            update_install::AutoInstallPlan::WindowsInstaller => {
                match update_install::start_windows_install(&version, &path) {
                    Ok(()) => {
                        // 安装已开始：旧失败 / 待手动记录作废，结果由待办标记回传。
                        update_install::clear_install_state();
                        self.updates.status = update::State::Installing {
                            version: version.clone(),
                            path,
                        };
                        cx.notify();
                        self.schedule_quit_after_install(cx);
                    }
                    Err(message) => {
                        update_install::record_install_failure(&version, &path, &message);
                        self.updates.status = update::State::InstallFailed {
                            version,
                            path,
                            message,
                        };
                        cx.notify();
                    }
                }
            }
            update_install::AutoInstallPlan::MacDmg => {
                match update_install::start_mac_install(&version, &path) {
                    Ok(plan) => {
                        update_install::clear_install_state();
                        let app_bundle = plan.app_bundle.clone();
                        let ui_version = version.clone();
                        let ui_path = path.clone();
                        self.updates.status = update::State::Installing {
                            version: version.clone(),
                            path,
                        };
                        cx.notify();
                        let (tx, rx) = async_channel::bounded(1);
                        std::thread::spawn(move || {
                            let _ = tx.send_blocking(update_install::run_mac_install(&plan));
                        });
                        cx.spawn(async move |this, cx| {
                            let Ok(result) = rx.recv().await else {
                                return;
                            };
                            let _ = this.update(cx, |this, cx| match result {
                                Ok(()) => {
                                    update_install::spawn_mac_relaunch(&app_bundle);
                                    this.updates.status = update::State::Restarting {
                                        version: ui_version.clone(),
                                    };
                                    cx.notify();
                                    this.schedule_quit_after_install(cx);
                                }
                                Err(message) => {
                                    // 没换包成功：清掉待办并落盘失败原因，供重启后重试。
                                    update_install::clear_pending();
                                    update_install::record_install_failure(
                                        &ui_version,
                                        &ui_path,
                                        &message,
                                    );
                                    this.updates.status = update::State::InstallFailed {
                                        version: ui_version,
                                        path: ui_path,
                                        message,
                                    };
                                    cx.notify();
                                }
                            });
                        })
                        .detach();
                    }
                    Err(message) => {
                        update_install::record_install_failure(&version, &path, &message);
                        self.updates.status = update::State::InstallFailed {
                            version,
                            path,
                            message,
                        };
                        cx.notify();
                    }
                }
            }
            update_install::AutoInstallPlan::Unsupported(reason) => {
                // 落盘「已下载待手动安装」：同版本不再自动下载，重启后仍能看到入口。
                update_install::record_ready_install(&version, &path);
                self.show_notice(reason);
                self.updates.status = update::State::Ready { version, path };
                cx.notify();
            }
        }
    }

    /// 展示「正在安装 → 即将重启」，随后退出主进程：
    /// Windows 让更新助手替换文件并由安装器拉起新版；macOS 由已派发的 `open -n` 重启。
    pub(crate) fn schedule_quit_after_install(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(900))
                .await;
            let restarting = this
                .update(cx, |this, cx| {
                    let version = match &this.updates.status {
                        update::State::Installing { version, .. }
                        | update::State::Restarting { version } => version.clone(),
                        // 安装状态已被失败等状态替换：不要退出，留下胶囊展示原因。
                        _ => return false,
                    };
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
            let _ = this.update(cx, |_, cx| cx.quit());
        })
        .detach();
    }

}
