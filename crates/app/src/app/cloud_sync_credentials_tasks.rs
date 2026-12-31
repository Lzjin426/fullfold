//! 云同步安全存储串行队列执行与回执处理（从 `cloud_sync_credentials.rs` 拆出）。

use super::{
    delete_failure_text, restore_failure_text, save_failure_text,
};
use crate::app::cloud_sync_actions::cloud_sync_now_ms;
use crate::state::cloud_credentials::{
    CREDENTIAL_ACCOUNT, CredentialFailure, CredentialLink, CredentialService, CredentialVault,
    decode_credential, encode_credential, load_or_create_instance_id, receipt_is_current,
};
use crate::state::cloud_sync::{
    CloudCredentialAction, CloudCredentialKind, CloudCredentialReason, CloudCredentialTask,
    CloudSyncErrorCategory, CloudSyncPage, CloudSyncPrefs, restore_failure_category,
    restore_from_secure_store, restore_session_plan, save_prefs_for,
};
use crate::ui::settings_modal::SettingsTab;
use crate::*;

enum CredentialTaskOutcome {
    Read(std::result::Result<Option<(String, Vec<u8>)>, CredentialFailure>),
    Write(std::result::Result<(), CredentialFailure>),
    Delete(std::result::Result<(), CredentialFailure>),
}

impl AppView {
    pub(crate) fn cloud_sync_pump_credential_queue(&mut self, cx: &mut Context<Self>) {
        if self.cloud_sync.credential_in_flight.is_some() {
            return;
        }
        loop {
            let Some(task) = self.cloud_sync.credential_queue.pop_front() else {
                self.cloud_sync.refresh_credential_busy_flags();
                return;
            };
            let stale_generation = task.generation != self.cloud_sync.credential_generation;
            if task.kind() == CloudCredentialKind::Read
                && (stale_generation || !self.cloud_sync.credential_restoring)
            {
                continue;
            }
            // 尚未开始的旧库保存任务在切库/关闭授权后直接作废；删除任务始终按序执行。
            if matches!(task.action, CloudCredentialAction::Write { .. }) && stale_generation {
                continue;
            }
            let vault: CredentialVault = self.cloud_credentials.clone();
            self.cloud_sync.credential_in_flight = Some((task.id, task.kind()));
            cx.spawn(async move |this, cx| {
                let outcome = match &task.action {
                    CloudCredentialAction::Read { key, .. } => {
                        CredentialTaskOutcome::Read(vault.read(cx, key).await)
                    }
                    CloudCredentialAction::Write { key, link, target } => {
                        let result = match encode_credential(link, target) {
                            Ok(bytes) => vault.write(cx, key, CREDENTIAL_ACCOUNT, &bytes).await,
                            Err(error) => Err(error),
                        };
                        CredentialTaskOutcome::Write(result)
                    }
                    CloudCredentialAction::Delete { key } => {
                        CredentialTaskOutcome::Delete(vault.delete(cx, key).await)
                    }
                };
                let _ = this.update(cx, |this, cx| {
                    this.cloud_sync_finish_credential_task(task, outcome, cx);
                });
            })
            .detach();
            return;
        }
    }

    fn cloud_sync_finish_credential_task(
        &mut self,
        task: CloudCredentialTask,
        outcome: CredentialTaskOutcome,
        cx: &mut Context<Self>,
    ) {
        if self
            .cloud_sync
            .credential_in_flight
            .is_some_and(|(id, _)| id == task.id)
        {
            self.cloud_sync.credential_in_flight = None;
        }
        match outcome {
            CredentialTaskOutcome::Read(result) => self.cloud_sync_finish_read(task, result, cx),
            CredentialTaskOutcome::Write(result) => self.cloud_sync_finish_write(task, result, cx),
            CredentialTaskOutcome::Delete(result) => {
                self.cloud_sync_finish_delete(task, result, cx)
            }
        }
        self.cloud_sync.refresh_credential_busy_flags();
        self.cloud_sync_pump_credential_queue(cx);
        cx.notify();
    }

    fn cloud_sync_finish_read(
        &mut self,
        task: CloudCredentialTask,
        result: std::result::Result<Option<(String, Vec<u8>)>, CredentialFailure>,
        cx: &mut Context<Self>,
    ) {
        let current = receipt_is_current(
            task.generation,
            &task.library_stamp,
            &task.profile_key,
            self.cloud_sync.credential_generation,
            self.cloud_sync_stamp().as_deref(),
            self.cloud_sync.profile_key.as_deref(),
        );
        if !current {
            return;
        }
        self.cloud_sync.credential_restoring = false;
        let CloudCredentialAction::Read { key, link } = &task.action else {
            return;
        };
        let eligible = self
            .cloud_sync
            .profile
            .as_ref()
            .is_some_and(|profile| {
                restore_from_secure_store(profile)
                    && CredentialService::from_profile(
                        profile.provider,
                        &profile.endpoint,
                        &profile.bucket,
                        &profile.region,
                        &profile.prefix,
                    ) == link.service
            });
        if !eligible {
            return;
        }
        let failure = match result {
            Ok(Some((account, bytes))) => match decode_credential(link, &account, &bytes) {
                Ok(credential) => {
                    let target = credential.into_target(&link.service);
                    let now = cloud_sync_now_ms();
                    // 重启后若仍处限流等待期：允许恢复连接，但保留截止时间直到到期前不联网。
                    let pending_rate_limit = self.cloud_sync.profile.as_ref().and_then(|profile| {
                        (profile.last_error == Some(CloudSyncErrorCategory::RateLimited))
                            .then_some(profile.retry_after_until_ms)
                            .flatten()
                            .filter(|until| *until > now)
                            .map(|until| {
                                (
                                    until,
                                    profile.last_error_at,
                                    profile.last_error_message.clone(),
                                )
                            })
                    });
                    let has_pending_rate_limit = pending_rate_limit.is_some();
                    self.cloud_sync.mark_connected(target);
                    if let Some((until, error_at, message)) = pending_rate_limit
                        && let Some(profile) = self.cloud_sync.profile.as_mut()
                    {
                        profile.last_error = Some(CloudSyncErrorCategory::RateLimited);
                        let previous_attempt = profile.last_attempt_at;
                        profile.last_attempt_at = previous_attempt.or(error_at);
                        profile.last_error_message = message;
                        profile.last_error_at = error_at;
                        profile.retry_after_until_ms = Some(until);
                    }
                    self.cloud_sync.credential_notice = None;
                    self.cloud_sync.credential_error = None;
                    self.cloud_sync.page = CloudSyncPage::Connected;
                    if let Some(profile) = self.cloud_sync.profile.as_mut() {
                        if !has_pending_rate_limit
                            && !matches!(
                                profile.last_error,
                                Some(
                                    CloudSyncErrorCategory::Blocked
                                        | CloudSyncErrorCategory::SecureStoreFailed
                                        | CloudSyncErrorCategory::NeedsAuth
                                        | CloudSyncErrorCategory::RestartNeedsCreds
                                )
                            )
                        {
                            profile.clear_failure();
                        }
                    }
                    if let (Some(info), Some(profile)) = (
                        self.cloud_credential_library_for_tasks(),
                        self.cloud_sync.profile.as_ref(),
                    ) {
                        save_prefs_for(&info, Some(profile));
                    }
                    // 恢复成功只建立会话；仅原意愿为自动同步时触发一次同步，手动恢复保持仅重连。
                    let trigger_sync = self
                        .cloud_sync
                        .profile
                        .as_ref()
                        .and_then(restore_session_plan)
                        .is_some_and(|plan| plan.trigger_sync);
                    self.cloud_sync_push_session(trigger_sync, cx);
                    self.cloud_sync_request_status(cx);
                    self.cloud_sync_request_pending(cx);
                    if self.window_controls.settings_tab == Some(SettingsTab::CloudSync)
                        && !self.cloud_sync.conflicts_loaded
                        && !self.cloud_sync.conflicts_pending
                    {
                        self.cloud_sync_request_conflicts(cx);
                    }
                    self.show_notice(
                        crate::i18n::t("已从系统安全存储恢复凭据并建立连接").to_string(),
                    );
                    return;
                }
                Err(error) => error,
            },
            Ok(None) => CredentialFailure::Missing,
            Err(error) => error,
        };
        let cleanup_key = if failure == CredentialFailure::Invalid {
            Some(key.clone())
        } else {
            None
        };
        self.cloud_sync_fail_restore(failure, cleanup_key, cx);
    }

    fn cloud_credential_library_for_tasks(&self) -> Option<LibraryInfo> {
        self.lib
            .clone()
            .filter(|_| !self.is_fake && !self.quiet_gallery_active())
    }

    pub(crate) fn cloud_sync_fail_restore_without_task(
        &mut self,
        failure: CredentialFailure,
        cx: &mut Context<Self>,
    ) {
        self.cloud_sync_fail_restore(failure, None, cx);
        cx.notify();
    }

    fn cloud_sync_fail_restore(
        &mut self,
        failure: CredentialFailure,
        cleanup_key: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let message = restore_failure_text(failure);
        let category = restore_failure_category(failure);
        // 安全保存与自动同步意愿都不因一次读取失败被隐式改掉；
        // 只暂停本次会话连接，等重新输入凭据连接后恢复。
        self.cloud_sync
            .pause_for_restore_failure(category, &message, cloud_sync_now_ms());
        if let Some(info) = self.cloud_credential_library_for_tasks() {
            save_prefs_for(&info, self.cloud_sync.profile.as_ref());
        }
        self.cloud_sync.credential_generation =
            self.cloud_sync.credential_generation.wrapping_add(1);
        self.cloud_sync.credential_notice = Some(message.clone());
        self.cloud_sync.credential_error = None;
        if let (Some(stamp), Some(key)) = (self.cloud_sync_stamp(), cleanup_key) {
            let generation = self.cloud_sync.credential_generation;
            self.cloud_sync_enqueue_credential_task_with_generation(
                CloudCredentialAction::Delete { key },
                CloudCredentialReason::CleanupInvalid,
                self.cloud_sync.profile_key.clone().unwrap_or_default(),
                stamp,
                generation,
                cx,
            );
        }
        if let Some(stamp) = self.cloud_sync_stamp() {
            self.bg.send(Job::CloudSync(CloudJob::Disconnect {
                library_stamp: stamp,
            }));
        }
        self.show_notice(message);
    }

    fn cloud_sync_finish_write(
        &mut self,
        task: CloudCredentialTask,
        result: std::result::Result<(), CredentialFailure>,
        cx: &mut Context<Self>,
    ) {
        let current = receipt_is_current(
            task.generation,
            &task.library_stamp,
            &task.profile_key,
            self.cloud_sync.credential_generation,
            self.cloud_sync_stamp().as_deref(),
            self.cloud_sync.profile_key.as_deref(),
        ) && self
            .cloud_sync
            .profile
            .as_ref()
            .is_some_and(|profile| profile.secure_store);
        if !current {
            // 迟到完成的写入：凭据目标已失效（切库/断开/关闭授权），补发删除防止残留。
            if result.is_ok()
                && let CloudCredentialAction::Write { key, .. } = &task.action
                && let Some(stamp) = self.cloud_sync_stamp()
            {
                self.cloud_sync
                    .queue_stale_write_cleanup(key.clone(), stamp);
            }
            return;
        }
        self.cloud_sync.credential_saving = false;
        match result {
            Ok(()) => {
                self.cloud_sync.credential_error = None;
                if let Some(profile) = self.cloud_sync.profile.as_mut() {
                    profile.clear_secure_store_failure();
                }
                if let Some(info) = self.cloud_credential_library_for_tasks() {
                    save_prefs_for(&info, self.cloud_sync.profile.as_ref());
                }
                self.show_notice(crate::i18n::t("系统安全保存已开启").to_string());
            }
            Err(failure) => {
                let message = save_failure_text(failure);
                self.cloud_sync
                    .record_secure_store_failure(&message, cloud_sync_now_ms());
                if let Some(info) = self.cloud_credential_library_for_tasks() {
                    save_prefs_for(&info, self.cloud_sync.profile.as_ref());
                }
                self.cloud_sync.credential_generation =
                    self.cloud_sync.credential_generation.wrapping_add(1);
                self.cloud_sync.credential_error = Some(message.clone());
                self.show_notice(message);
            }
        }
    }

    /// 重新填写凭据成功且原先开启系统安全保存：确认后更新为新凭据；服务目标变化时清理旧条目。
    pub(crate) fn cloud_sync_finish_reconnect_secure_update(
        &mut self,
        old_profile: &Option<CloudSyncPrefs>,
        target: &fullfold_core::CloudSyncTarget,
        cx: &mut Context<Self>,
    ) {
        let Some(info) = self.cloud_credential_library_for_tasks() else {
            return;
        };
        let Some(old) = old_profile.as_ref() else {
            return;
        };
        let old_service = CredentialService::from_profile(
            old.provider,
            &old.endpoint,
            &old.bucket,
            &old.region,
            &old.prefix,
        );
        let new_service = CredentialService::from_target(target);
        if old_service != new_service
            && let Some(link) = self.cloud_credential_link_for_tasks(&info, old_service)
            && let Some(stamp) = self.cloud_sync_stamp()
        {
            self.cloud_sync_queue_detached_delete(link.key, stamp, cx);
        }
        self.cloud_sync_enable_secure_store_now(info, cx);
    }

    fn cloud_credential_link_for_tasks(
        &self,
        info: &LibraryInfo,
        service: CredentialService,
    ) -> Option<CredentialLink> {
        let instance_id = load_or_create_instance_id()?;
        let edition = crate::edition::current().app_dir();
        Some(CredentialLink::new(
            edition,
            &info.id,
            &info.root.display().to_string(),
            &instance_id,
            service,
        ))
    }

    fn cloud_sync_finish_delete(
        &mut self,
        task: CloudCredentialTask,
        result: std::result::Result<(), CredentialFailure>,
        cx: &mut Context<Self>,
    ) {
        let current = task.generation == self.cloud_sync.credential_generation
            && self.cloud_sync_stamp().as_deref() == Some(task.library_stamp.as_str());
        if !current {
            return;
        }
        match task.reason {
            CloudCredentialReason::Disconnect => {
                self.cloud_sync.credential_deleting = false;
                match result {
                    Ok(()) => {
                        self.cloud_sync.credential_error = None;
                    }
                    Err(_) => {
                        let message = delete_failure_text();
                        self.cloud_sync.credential_error = Some(message.clone());
                        self.show_notice(message);
                    }
                }
            }
            CloudCredentialReason::ToggleOff => {
                let still_off = self.cloud_sync.profile_key.as_deref()
                    == Some(task.profile_key.as_str())
                    && self
                        .cloud_sync
                        .profile
                        .as_ref()
                        .is_some_and(|profile| !profile.secure_store);
                if !still_off {
                    return;
                }
                if let Err(_failure) = result {
                    let message = delete_failure_text();
                    self.cloud_sync.credential_deleting = false;
                    self.cloud_sync.credential_error = Some(message.clone());
                    self.show_notice(message);
                } else {
                    self.cloud_sync.credential_deleting = false;
                    self.cloud_sync.credential_error = None;
                    if let Some(profile) = self.cloud_sync.profile.as_mut() {
                        profile.clear_secure_store_failure();
                    }
                    if let Some(info) = self.cloud_credential_library_for_tasks() {
                        save_prefs_for(&info, self.cloud_sync.profile.as_ref());
                    }
                    self.show_notice(
                        crate::i18n::t("已关闭系统安全保存并移除本机保存的凭据").to_string(),
                    );
                }
            }
            CloudCredentialReason::CleanupInvalid => {
                if result.is_err() {
                    let message = delete_failure_text();
                    self.cloud_sync.credential_error = Some(message.clone());
                    self.show_notice(message);
                }
            }
            CloudCredentialReason::Restore => {}
            CloudCredentialReason::Save => {}
        }
        cx.notify();
    }
}
