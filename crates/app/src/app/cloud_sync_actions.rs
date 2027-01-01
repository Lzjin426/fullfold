//! 设置 → 云同步：界面动作、会话配置与回到原窗口刷新。

use crate::state::cloud_sync::{
    CloudSyncPage, CloudSyncRunUi, auto_toggle_triggers_sync, library_pref_key, load_prefs_for,
    save_prefs_for, sanitize_error_message,
};
use crate::ui::settings_modal::SettingsTab;
use crate::*;
use fullfold_core::{CloudSyncAction, CloudSyncProgress, CloudSyncTarget};

pub(crate) fn cloud_sync_now_ms() -> i64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

/// 错误文案脱敏：同时替换当前目标里的账号/密码/令牌，避免写进偏好或展示。
pub(crate) fn cloud_sync_sanitize_error(message: &str, target: Option<&CloudSyncTarget>) -> String {
    let mut out = sanitize_error_message(message);
    if let Some(target) = target {
        let mut secrets: Vec<&str> = vec![target.secret.as_str(), target.username.as_str()];
        if let Some(token) = target.session_token.as_deref() {
            secrets.push(token);
        }
        for secret in secrets {
            let secret = secret.trim();
            if secret.len() >= 3 {
                out = out.replace(secret, "<redacted>");
            }
        }
    }
    out
}

fn cloud_sync_confirm_pending(state: &crate::state::cloud_sync::CloudSyncState) -> bool {
    state.confirm_action.is_some()
        || state.confirm_disconnect
        || state.confirm_create
        || state.confirm_join
        || state.confirm_change_account
        || state.confirm_disable_secure
        || state.reconnect_confirm_secure
}

impl AppView {
    pub(crate) fn cloud_sync_stamp(&self) -> Option<String> {
        self.lib.as_ref().map(bg::library_stamp)
    }

    pub(crate) fn cloud_sync_reset_for_library(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let info = self.lib.clone().filter(|_| !self.is_fake);
        let pending_ready = self.cloud_sync.pending_merge_ready.take();
        let current_stamp = self.cloud_sync_stamp();
        self.cloud_sync.reset_for_library();
        if let Some(stamp) = current_stamp {
            // 切库/重载：先停旧自动会话，避免旧库定时器继续触发。
            self.bg.send(Job::CloudSync(CloudJob::Disconnect {
                library_stamp: stamp,
            }));
        }
        if let Some(info) = info {
            let key = library_pref_key(&info);
            let pending_matches = pending_ready
                .as_ref()
                .is_some_and(|ready| ready.dest_root == info.root);
            if pending_matches {
                let ready = pending_ready.expect("已确认匹配的合并准备结果");
                let prefs =
                    crate::state::cloud_sync::merge_ready_prefs(&ready.target, &ready.result);
                save_prefs_for(&info, Some(&prefs));
                self.cloud_sync.enter_merge_sync_choice(
                    key,
                    prefs,
                    ready.target,
                    ready.result,
                );
                self.sync_cloud_sync_inputs(window, cx);
                self.cloud_sync_push_session(false, cx);
                self.cloud_sync_request_status(cx);
                self.cloud_sync_request_pending(cx);
                cx.notify();
                return;
            }
            if let Some(ready) = pending_ready {
                self.bg.send(Job::CloudSync(CloudJob::MergeDiscard {
                    dest_root: ready.dest_root,
                }));
            }
            let profile = load_prefs_for(&info);
            let restore_pending = profile
                .as_ref()
                .is_some_and(crate::state::cloud_sync::restore_from_secure_store);
            self.cloud_sync.apply_loaded_profile(key, profile);
            self.sync_cloud_sync_inputs(window, cx);
            if restore_pending {
                // 先只读恢复一次；恢复失败/无凭据时不得额外触发状态/待发或自动任务。
                self.cloud_sync_begin_restore(cx);
            } else {
                self.cloud_sync_request_status(cx);
                self.cloud_sync_request_pending(cx);
                if self.window_controls.settings_tab == Some(SettingsTab::CloudSync)
                    && self.cloud_sync.profile.is_some()
                    && !self.cloud_sync.conflicts_loaded
                    && !self.cloud_sync.conflicts_pending
                {
                    self.cloud_sync_request_conflicts(cx);
                }
            }
        } else {
            self.cloud_sync.apply_loaded_profile(String::new(), None);
            self.sync_cloud_sync_inputs(window, cx);
            self.cloud_sync_request_status(cx);
        }
    }

    pub(crate) fn cloud_sync_enter(&mut self, cx: &mut Context<Self>) {
        if !self.is_fake {
            self.cloud_sync_request_local_summary(cx);
        }
        if self.cloud_sync_stamp().is_some() && !self.is_fake {
            self.cloud_sync_request_status(cx);
            self.cloud_sync_request_pending(cx);
            if self.cloud_sync.profile.is_some()
                && !self.cloud_sync.conflicts_loaded
                && !self.cloud_sync.conflicts_pending
            {
                self.cloud_sync_request_conflicts(cx);
            }
        }
    }

    pub(crate) fn cloud_sync_request_local_summary(&mut self, cx: &mut Context<Self>) {
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        if self.is_fake {
            return;
        }
        self.cloud_sync.local_summary_request_id =
            self.cloud_sync.local_summary_request_id.wrapping_add(1);
        let request_id = self.cloud_sync.local_summary_request_id;
        self.bg.send(Job::CloudSync(CloudJob::LocalSummary {
            request_id,
            library_stamp: stamp,
        }));
        cx.notify();
    }

    pub(crate) fn cloud_sync_request_status(&mut self, cx: &mut Context<Self>) {
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        if self.is_fake || self.cloud_sync.status_pending {
            return;
        }
        self.cloud_sync.status_request_id = self.cloud_sync.status_request_id.wrapping_add(1);
        let request_id = self.cloud_sync.status_request_id;
        self.cloud_sync.status_pending = true;
        self.bg.send(Job::CloudSync(CloudJob::Status {
            request_id,
            library_stamp: stamp,
        }));
        cx.notify();
    }

    pub(crate) fn cloud_sync_request_conflicts(&mut self, cx: &mut Context<Self>) {
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        if self.is_fake || self.quiet_gallery_active() || self.cloud_sync.conflicts_pending {
            return;
        }
        self.cloud_sync.conflicts_request_id = self.cloud_sync.conflicts_request_id.wrapping_add(1);
        self.cloud_sync.conflicts_request_seq =
            self.cloud_sync.conflicts_request_seq.wrapping_add(1);
        let request_id = self.cloud_sync.conflicts_request_id;
        self.cloud_sync.conflicts_pending = true;
        self.cloud_sync.conflicts_error = None;
        self.bg.send(Job::CloudSync(CloudJob::Conflicts {
            request_id,
            library_stamp: stamp,
        }));
        cx.notify();
    }

    pub(crate) fn cloud_sync_test_connection(
        &mut self,
        inspect_on_success: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        if self.cloud_sync.test.pending
            || self.cloud_sync.run.pending
            || self.cloud_sync.inspect_pending
        {
            return;
        }
        let target = match self.cloud_sync.build_target() {
            Ok(target) => target,
            Err(key) => {
                self.cloud_sync.test.result = Some(Err(crate::i18n::t(&key).to_string()));
                cx.notify();
                return;
            }
        };
        self.cloud_sync.test.request_id = self.cloud_sync.test.request_id.wrapping_add(1);
        let request_id = self.cloud_sync.test.request_id;
        self.cloud_sync.test.pending = true;
        self.cloud_sync.test.result = None;
        self.cloud_sync.test.inspect_on_success = inspect_on_success;
        self.cloud_sync.inspect_error = None;
        self.cloud_sync.inspection = None;
        self.cloud_sync.inspected_target = None;
        self.cloud_sync.confirm_create = false;
        self.cloud_sync.confirm_join = false;
        self.bg.send(Job::CloudSync(CloudJob::Test {
            request_id,
            library_stamp: stamp,
            target,
        }));
        cx.notify();
    }

    pub(crate) fn cloud_sync_begin_confirm(
        &mut self,
        action: CloudSyncAction,
        cx: &mut Context<Self>,
    ) {
        if let Err(key) = self.cloud_sync.build_target() {
            self.show_notice(crate::i18n::t(&key).to_string());
            return;
        }
        self.cloud_sync.confirm_action = Some(action);
        self.cloud_sync.confirm_disconnect = false;
        self.cloud_sync.confirm_create = false;
        self.cloud_sync.confirm_join = false;
        cx.notify();
    }

    pub(crate) fn cloud_sync_cancel_confirm(&mut self, cx: &mut Context<Self>) {
        let reconnect_pending = self.cloud_sync.reconnect_confirm_secure;
        self.cloud_sync.confirm_action = None;
        self.cloud_sync.confirm_disconnect = false;
        self.cloud_sync.confirm_create = false;
        self.cloud_sync.confirm_join = false;
        self.cloud_sync.confirm_change_account = false;
        self.cloud_sync.confirm_disable_secure = false;
        self.cloud_sync.reconnect_confirm_secure = false;
        if reconnect_pending && !self.cloud_sync.run.pending {
            self.cloud_sync.run_target = None;
        }
        cx.notify();
    }

    pub(crate) fn cloud_sync_confirm_run(&mut self, cx: &mut Context<Self>) {
        if self.cloud_sync.run.pending || self.cloud_sync.test.pending {
            return;
        }
        let Some(action) = self.cloud_sync.confirm_action.take() else {
            return;
        };
        self.cloud_sync_start_run(action, None, cx);
    }

    pub(crate) fn cloud_sync_start_manual(
        &mut self,
        action: CloudSyncAction,
        cx: &mut Context<Self>,
    ) {
        if self.cloud_sync.run.pending
            || self.cloud_sync.test.pending
            || self.cloud_sync.inspect_pending
            || cloud_sync_confirm_pending(&self.cloud_sync)
        {
            return;
        }
        let Some(target) = self.cloud_sync.active_target.clone() else {
            self.show_notice(crate::i18n::t("请先重新输入凭据连接云端").to_string());
            return;
        };
        self.cloud_sync_start_run(action, Some(target), cx);
    }

    pub(crate) fn cloud_sync_start_run(
        &mut self,
        action: CloudSyncAction,
        existing_target: Option<CloudSyncTarget>,
        cx: &mut Context<Self>,
    ) {
        self.cloud_sync_start_run_expected(action, existing_target, None, cx);
    }

    pub(crate) fn cloud_sync_start_run_expected(
        &mut self,
        action: CloudSyncAction,
        existing_target: Option<CloudSyncTarget>,
        expected_library_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        if self.cloud_sync.run.pending
            || self.cloud_sync.test.pending
            || self.cloud_sync.inspect_pending
        {
            return;
        }
        let now = cloud_sync_now_ms();
        if let Some(wait_ms) = self.cloud_sync.limit_wait_ms(now) {
            let secs = wait_ms.div_ceil(1000);
            let message = crate::i18n::tf(
                "云端限流等待中，请在 {} 秒后重试",
                &[("0", format!("{}", secs))],
            )
            .to_string();
            self.cloud_sync.run.error = Some(message.clone());
            self.show_notice(message);
            cx.notify();
            return;
        }
        let target = match existing_target {
            Some(target) => target,
            None => match self.cloud_sync.build_target() {
                Ok(target) => target,
                Err(key) => {
                    self.cloud_sync.run.error = Some(crate::i18n::t(&key).to_string());
                    cx.notify();
                    return;
                }
            },
        };
        if let Some(profile) = self.cloud_sync.profile.as_mut() {
            profile.record_attempt(now);
            if let Some(info) = self.lib.clone().filter(|_| !self.is_fake) {
                save_prefs_for(&info, Some(profile));
            }
        }
        let request_id = self.cloud_sync.run.request_id.wrapping_add(1);
        self.cloud_sync.run = CloudSyncRunUi {
            pending: true,
            request_id,
            auto: false,
            action: Some(action),
            progress: Some(crate::state::cloud_sync::CloudSyncProgressView::new(
                CloudSyncProgress::Connecting,
                web_time::Instant::now(),
            )),
            clock_scheduled: false,
            error: None,
            retry: None,
            last_summary: self.cloud_sync.run.last_summary.clone(),
            remaining_batches: 0,
            remaining_recovery: 0,
        };
        self.cloud_sync.run_target = Some(target.clone());
        self.cloud_sync.confirm_action = None;
        self.cloud_sync.confirm_disconnect = false;
        self.cloud_sync.confirm_create = false;
        self.cloud_sync.confirm_join = false;
        self.cloud_sync.confirm_change_account = false;
        self.bg.send(Job::CloudSync(CloudJob::Run {
            request_id,
            library_stamp: stamp,
            action,
            target,
            expected_library_id,
        }));
        cx.notify();
    }

    /// 加入已有云端图库后本地图库 ID 采用远端身份：同步更新窗口信息与偏好键。
    pub(crate) fn cloud_sync_adopt_library_identity(&mut self, new_id: Option<&str>) {
        let Some(new_id) = new_id.map(str::trim).filter(|id| !id.is_empty()) else {
            return;
        };
        let Some(old_info) = self.lib.clone().filter(|_| !self.is_fake) else {
            return;
        };
        if old_info.id == new_id {
            return;
        }
        let mut new_info = old_info.clone();
        new_info.id = new_id.to_string();
        let new_key = library_pref_key(&new_info);
        self.lib = Some(new_info.clone());
        #[cfg(not(target_family = "wasm"))]
        if let Ok(mut status) = self.bridge_status.lock()
            && status.library.as_deref() == Some(old_info.id.as_str())
        {
            status.library = Some(new_info.id.clone());
        }
        self.cloud_sync.rekey_profile(new_key);
        save_prefs_for(&old_info, None);
        if let Some(profile) = self.cloud_sync.profile.clone() {
            save_prefs_for(&new_info, Some(&profile));
        }
    }

    pub(crate) fn cloud_sync_toggle_auto(&mut self, cx: &mut Context<Self>) {
        let Some(profile) = self.cloud_sync.profile.as_mut() else {
            return;
        };
        let next = !profile.auto_sync;
        profile.auto_sync = next;
        if let Some(info) = self.lib.clone().filter(|_| !self.is_fake) {
            save_prefs_for(&info, self.cloud_sync.profile.as_ref());
        }
        let active = self.cloud_sync.active_target.is_some();
        // 只切自动同步意愿：不因开启/关闭改写安全保存；开启且连接活跃时由后台立即触发一轮同步，关闭不触发。
        let trigger = auto_toggle_triggers_sync(next, active);
        self.cloud_sync_push_session(trigger, cx);
        if !next && self.cloud_sync.run.auto {
            let last_summary = self.cloud_sync.run.last_summary.take();
            self.cloud_sync.run = CloudSyncRunUi {
                request_id: self.cloud_sync.run.request_id.wrapping_add(1),
                last_summary,
                ..CloudSyncRunUi::default()
            };
            self.cloud_sync.run_target = None;
        }
        if !next {
            self.cloud_sync_request_status(cx);
        }
        let notice = if next {
            if active {
                crate::i18n::t("已开启自动同步：本机改动自动上传；启动或切回应用会立即核对；应用后台运行时约每 2 分钟自动核对云端更新")
            } else {
                crate::i18n::t("已保存自动同步意愿；重新输入凭据连接后将恢复并触发一次同步")
            }
        } else {
            crate::i18n::t("已关闭自动同步，不会在后台自动联网")
        };
        self.show_notice(notice.to_string());
        cx.notify();
    }

    pub(crate) fn cloud_sync_push_session(&mut self, trigger: bool, cx: &mut Context<Self>) {
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        let profile = self.cloud_sync.profile.clone();
        let auto_sync = profile.as_ref().is_some_and(|profile| profile.auto_sync)
            && self.cloud_sync.active_target.is_some()
            && !self.cloud_sync.awaiting_sync_choice;
        let target = if auto_sync {
            self.cloud_sync.active_target.clone()
        } else {
            None
        };
        if let (Some(profile), Some(target)) = (profile.as_ref(), target.as_ref()) {
            if let Some(until) = profile.retry_after_until_ms {
                if until > cloud_sync_now_ms() {
                    self.bg.send(Job::CloudSync(CloudJob::RetryFloor {
                        library_stamp: stamp.clone(),
                        target: target.clone(),
                        retry_after_until_ms: until,
                    }));
                }
            }
        }
        self.bg.send(Job::CloudSync(CloudJob::UpdateSession {
            library_stamp: stamp,
            target,
            auto_sync,
            trigger: trigger && auto_sync,
        }));
        cx.notify();
    }

    /// 兼容旧入口：真实断开路径见 flow_actions 的 cloud_sync_disconnect_from_panel。
    pub(crate) fn cloud_sync_disconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.cloud_sync.confirm_disconnect {
            self.cloud_sync_disconnect_from_panel(window, cx);
        } else {
            self.cloud_sync.confirm_disconnect = true;
            self.cloud_sync.confirm_action = None;
            cx.notify();
        }
    }

    pub(crate) fn cloud_sync_refresh_selected_item(&mut self) {
        if self.collection.selection.is_empty()
            || crate::state::external_search::selected_external_item(
                &self.collection.items,
                &self.collection.selection,
            )
            .is_some()
        {
            return;
        }
        match self.collection.selection.len() {
            1 => self.bg.send(Job::Item {
                id: self.collection.selection[0].clone(),
                want_exif: true,
            }),
            _ => self.bg.send(Job::Items(self.collection.selection.clone())),
        }
    }

    pub(crate) fn cloud_sync_request_conflict_body(
        &mut self,
        conflict_id: &str,
        path: &std::path::Path,
        cx: &mut Context<Self>,
    ) {
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        if self.is_fake || self.quiet_gallery_active() {
            return;
        }
        if self.cloud_sync.conflict_body.loading_id.as_deref() == Some(conflict_id) {
            return;
        }
        self.cloud_sync.conflict_body.request_id =
            self.cloud_sync.conflict_body.request_id.wrapping_add(1);
        let request_id = self.cloud_sync.conflict_body.request_id;
        self.cloud_sync.conflict_body.loading_id = Some(conflict_id.to_string());
        self.cloud_sync.conflict_body.loaded_id = None;
        self.cloud_sync.conflict_body.error = None;
        self.cloud_sync.conflict_body.text = None;
        self.bg.send(Job::CloudSync(CloudJob::ReadConflictBody {
            request_id,
            library_stamp: stamp,
            path: path.to_path_buf(),
        }));
        cx.notify();
    }

    pub(crate) fn cloud_sync_resolve_title(
        &mut self,
        item_id: &ItemId,
        title: &str,
        cx: &mut Context<Self>,
    ) {
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        if self.cloud_sync.resolve_pending.is_some() {
            return;
        }
        self.cloud_sync.resolve_request_id = self.cloud_sync.resolve_request_id.wrapping_add(1);
        let request_id = self.cloud_sync.resolve_request_id;
        self.cloud_sync.resolve_pending = Some(item_id.clone());
        self.bg.send(Job::CloudSync(CloudJob::ResolveTitle {
            request_id,
            library_stamp: stamp,
            item_id: item_id.clone(),
            title: title.to_string(),
        }));
        cx.notify();
    }

    pub(crate) fn cloud_sync_on_app_query(&mut self, cx: &mut Context<Self>) {
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        if self.is_fake || self.quiet_gallery_active() {
            return;
        }
        let can_auto = self
            .cloud_sync
            .profile
            .as_ref()
            .is_some_and(|profile| profile.auto_sync)
            && self.cloud_sync.active_target.is_some()
            && !self.cloud_sync.awaiting_sync_choice;
        if can_auto {
            self.bg.send(Job::CloudSync(CloudJob::Foreground {
                library_stamp: stamp,
            }));
        }
        if self.window_controls.settings_tab == Some(SettingsTab::CloudSync) {
            self.cloud_sync_request_status(cx);
            self.cloud_sync_request_pending(cx);
        }
    }

    pub(crate) fn cloud_sync_shutdown(&self) {
        self.bg.send(Job::CloudSync(CloudJob::Shutdown));
    }
}

#[path = "cloud_sync_messages.rs"]
mod messages;
