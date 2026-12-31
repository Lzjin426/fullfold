//! 云同步系统安全存储：异步串行队列、启动/切库恢复、显式授权保存与断开删除。
//!
//! 所有系统调用只经 `App::{read,write,delete}_credentials`（或隔离替身）；本模块
//! 不打印、不记录任何凭据，回执一律校验代次、图库身份、目标绑定与当前 profile。

use crate::state::cloud_credentials::{
    CREDENTIAL_ACCOUNT, CredentialFailure, CredentialLink, CredentialService, CredentialVault,
    decode_credential, encode_credential, load_or_create_instance_id, receipt_is_current,
};
use crate::state::cloud_sync::{
    CloudCredentialAction, CloudCredentialKind, CloudCredentialReason, CloudCredentialTask,
    CloudSyncErrorCategory, CloudSyncPage, CloudSyncPrefs, save_prefs_for,
};
use crate::ui::settings_modal::SettingsTab;
use crate::*;
use crate::app::cloud_sync_actions::cloud_sync_now_ms;

enum CredentialOutcome {
    Read(std::result::Result<Option<(String, Vec<u8>)>, CredentialFailure>),
    Write(std::result::Result<(), CredentialFailure>),
    Delete(std::result::Result<(), CredentialFailure>),
}

fn restore_failure_text(failure: CredentialFailure) -> String {
    let key = match failure {
        CredentialFailure::Denied => {
            "需要重新授权：系统安全存储授权被拒绝，已停止自动读取；请重新输入凭据手动连接，连接后可再次选择系统安全保存。"
        }
        CredentialFailure::Unavailable => {
            "需要重新授权：系统安全存储不可用，已停止自动读取；请重新输入凭据手动连接，连接后可再次选择系统安全保存。"
        }
        CredentialFailure::Invalid => {
            "需要重新授权：系统安全存储中的本图库凭据已失效或与当前服务不匹配，请重新输入凭据手动连接并重新选择系统安全保存。"
        }
        CredentialFailure::Storage => {
            "需要重新授权：系统安全存储读取失败，请重新输入凭据手动连接并重新选择系统安全保存。"
        }
        CredentialFailure::Missing => {
            "需要重新授权：系统安全存储中没有本图库可用的凭据，请重新输入凭据手动连接并在连接后重新选择系统安全保存。"
        }
    };
    crate::i18n::t(key).to_string()
}

fn save_failure_text(failure: CredentialFailure) -> String {
    let key = match failure {
        CredentialFailure::Denied => {
            "系统安全存储授权被拒绝，未能保存凭据；本次仍可继续手动同步，稍后可重试开启。"
        }
        _ => "系统安全存储不可用，未能保存凭据；本次仍可继续手动同步，稍后可重试开启。",
    };
    crate::i18n::t(key).to_string()
}

fn delete_failure_text() -> String {
    crate::i18n::t("系统安全存储中的凭据删除失败，请稍后重试或在系统钥匙串中手动移除。").to_string()
}

impl AppView {
    fn cloud_credential_library(&self) -> Option<LibraryInfo> {
        self.lib
            .clone()
            .filter(|_| !self.is_fake && !self.quiet_gallery_active())
    }

    fn cloud_credential_service_from_profile(profile: &CloudSyncPrefs) -> CredentialService {
        CredentialService::from_profile(
            profile.provider,
            &profile.endpoint,
            &profile.bucket,
            &profile.region,
            &profile.prefix,
        )
    }

    fn cloud_credential_link_for(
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

    pub(crate) fn cloud_sync_secure_store_allowed(&self) -> bool {
        !crate::state::cloud_sync::cloud_sync_is_web_demo()
            && !self.is_fake
            && !self.quiet_gallery_active()
            && self.lib.is_some()
            && self
                .cloud_sync
                .profile
                .as_ref()
                .is_some_and(|p| p.secure_store)
    }

    /// 启动或切库后：仅对已授权安全保存的当前 profile 异步读取一次。
    pub(crate) fn cloud_sync_begin_restore(&mut self, cx: &mut Context<Self>) {
        let Some(info) = self.cloud_credential_library() else {
            return;
        };
        let Some(profile) = self.cloud_sync.profile.clone() else {
            return;
        };
        if !profile.secure_store {
            return;
        }
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        let service = Self::cloud_credential_service_from_profile(&profile);
        let Some(link) = self.cloud_credential_link_for(&info, service) else {
            self.cloud_sync_fail_restore_without_task(CredentialFailure::Unavailable, cx);
            return;
        };
        let Some(profile_key) = self.cloud_sync.profile_key.clone() else {
            return;
        };
        self.cloud_sync.credential_restoring = true;
        self.cloud_sync.credential_notice = None;
        self.cloud_sync.credential_error = None;
        self.cloud_sync_enqueue_credential_task(
            CloudCredentialAction::Read {
                key: link.key.clone(),
                link,
            },
            CloudCredentialReason::Restore,
            profile_key,
            stamp,
            cx,
        );
        cx.notify();
    }

    pub(crate) fn cloud_sync_toggle_secure_store(&mut self, cx: &mut Context<Self>) {
        if crate::state::cloud_sync::cloud_sync_is_web_demo() {
            return;
        }
        let Some(info) = self.cloud_credential_library() else {
            return;
        };
        if !self.cloud_sync.is_connected() {
            return;
        }
        let Some(profile) = self.cloud_sync.profile.clone() else {
            return;
        };
        if profile.secure_store {
            self.cloud_sync.confirm_disable_secure = true;
        } else {
            self.cloud_sync_enable_secure_store(info, profile, cx);
        }
        cx.notify();
    }

    /// 供三选/重新连接直接调用：允许系统安全保存（不改自动同步意愿）。
    pub(crate) fn cloud_sync_enable_secure_store_now(
        &mut self,
        info: LibraryInfo,
        cx: &mut Context<Self>,
    ) {
        if let Some(profile) = self.cloud_sync.profile.clone() {
            self.cloud_sync_enable_secure_store(info, profile, cx);
        }
    }

    /// 供三选直接关闭保存：只删本机保存的凭据，本次连接与自动同步保持不变。
    pub(crate) fn cloud_sync_disable_secure_store_now(
        &mut self,
        info: LibraryInfo,
        cx: &mut Context<Self>,
    ) {
        if self.cloud_sync.profile.is_some() {
            self.cloud_sync_disable_secure_store(info, cx);
        }
    }

    fn cloud_sync_enable_secure_store(
        &mut self,
        info: LibraryInfo,
        profile: CloudSyncPrefs,
        cx: &mut Context<Self>,
    ) {
        if self.cloud_sync.credential_saving {
            return;
        }
        let Some(target) = self.cloud_sync.active_target.clone() else {
            return;
        };
        // 只允许保存与当前 profile 完全一致的目标，防止表单改动后被写成别的站点。
        if CredentialService::from_target(&target)
            != Self::cloud_credential_service_from_profile(&profile)
        {
            self.cloud_sync.credential_error = Some(
                crate::i18n::t("当前连接目标与已保存配置不一致，请重新连接后再允许系统安全保存。")
                    .to_string(),
            );
            return;
        }
        let service = Self::cloud_credential_service_from_profile(&profile);
        let Some(link) = self.cloud_credential_link_for(&info, service) else {
            self.cloud_sync.credential_error = Some(
                crate::i18n::t("无法访问本机配置目录，不能写入系统安全存储；本次可继续同步。")
                    .to_string(),
            );
            if let Some(current) = self.cloud_sync.profile.as_mut() {
                current.secure_store = false;
                current.record_failure(
                    CloudSyncErrorCategory::SecureStoreFailed,
                    cloud_sync_now_ms(),
                    None,
                );
            }
            if let Some(current) = self.cloud_sync.profile.as_ref() {
                save_prefs_for(&info, Some(current));
            }
            return;
        };
        if encode_credential(&link, &target).is_err() {
            self.cloud_sync.credential_error = Some(save_failure_text(CredentialFailure::Invalid));
            if let Some(current) = self.cloud_sync.profile.as_mut() {
                current.secure_store = false;
                current.record_failure(
                    CloudSyncErrorCategory::SecureStoreFailed,
                    cloud_sync_now_ms(),
                    None,
                );
            }
            if let Some(current) = self.cloud_sync.profile.as_ref() {
                save_prefs_for(&info, Some(current));
            }
            return;
        }
        // 记录用户授权；自动同步意愿保持不变（安全保存只影响重启后能否自动重连）。
        if let Some(current) = self.cloud_sync.profile.as_mut() {
            current.secure_store = true;
            current.clear_failure();
        }
        save_prefs_for(&info, self.cloud_sync.profile.as_ref());
        self.cloud_sync.credential_generation =
            self.cloud_sync.credential_generation.wrapping_add(1);
        let generation = self.cloud_sync.credential_generation;
        self.cloud_sync.credential_saving = true;
        self.cloud_sync.credential_notice = None;
        self.cloud_sync.credential_error = None;
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        self.cloud_sync_enqueue_credential_task_with_generation(
            CloudCredentialAction::Write {
                key: link.key.clone(),
                link,
                target,
            },
            CloudCredentialReason::Save,
            self.cloud_sync.profile_key.clone().unwrap_or_default(),
            stamp,
            generation,
            cx,
        );
    }

    fn cloud_sync_disable_secure_store(&mut self, info: LibraryInfo, cx: &mut Context<Self>) {
        let Some(profile_before) = self.cloud_sync.profile.clone() else {
            return;
        };
        let service = Self::cloud_credential_service_from_profile(&profile_before);
        let link = self.cloud_credential_link_for(&info, service);
        if let Some(current) = self.cloud_sync.profile.as_mut() {
            current.secure_store = false;
        }
        save_prefs_for(&info, self.cloud_sync.profile.as_ref());
        self.cloud_sync.credential_generation =
            self.cloud_sync.credential_generation.wrapping_add(1);
        self.cloud_sync.credential_saving = false;
        self.cloud_sync.credential_notice = None;
        self.cloud_sync.credential_error = None;
        let Some(link) = link else {
            self.cloud_sync.credential_error = Some(delete_failure_text());
            self.show_notice(
                crate::i18n::t("已关闭系统安全保存，未能定位本机保存的凭据").to_string(),
            );
            return;
        };
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        self.cloud_sync.credential_deleting = true;
        let generation = self.cloud_sync.credential_generation;
        self.cloud_sync_enqueue_credential_task_with_generation(
            CloudCredentialAction::Delete { key: link.key },
            CloudCredentialReason::ToggleOff,
            self.cloud_sync.profile_key.clone().unwrap_or_default(),
            stamp,
            generation,
            cx,
        );
        self.show_notice(
            crate::i18n::t("已关闭系统安全保存并移除本机保存的凭据").to_string(),
        );
    }

    /// 断开前按当前库与 profile 目标派生安全键（清空界面状态后仍能删除对应条目）。
    pub(crate) fn cloud_sync_disconnect_delete_key(&self) -> Option<String> {
        let info = self.cloud_credential_library()?;
        let profile = self.cloud_sync.profile.clone()?;
        let service = Self::cloud_credential_service_from_profile(&profile);
        Some(self.cloud_credential_link_for(&info, service)?.key)
    }

    /// 断开连接后把删除任务排入串行队列（位于任何在途写入之后，避免迟到写入残留）。
    pub(crate) fn cloud_sync_queue_detached_delete(
        &mut self,
        key: String,
        stamp: String,
        cx: &mut Context<Self>,
    ) {
        let generation = self.cloud_sync.credential_generation;
        self.cloud_sync.credential_deleting = true;
        self.cloud_sync_enqueue_credential_task_with_generation(
            CloudCredentialAction::Delete { key },
            CloudCredentialReason::Disconnect,
            String::new(),
            stamp,
            generation,
            cx,
        );
    }

    fn cloud_sync_enqueue_credential_task(
        &mut self,
        action: CloudCredentialAction,
        reason: CloudCredentialReason,
        profile_key: String,
        stamp: String,
        cx: &mut Context<Self>,
    ) {
        let generation = self.cloud_sync.credential_generation;
        self.cloud_sync_enqueue_credential_task_with_generation(
            action,
            reason,
            profile_key,
            stamp,
            generation,
            cx,
        );
    }

    fn cloud_sync_enqueue_credential_task_with_generation(
        &mut self,
        action: CloudCredentialAction,
        reason: CloudCredentialReason,
        profile_key: String,
        library_stamp: String,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        self.cloud_sync.credential_next_id = self.cloud_sync.credential_next_id.wrapping_add(1);
        let id = self.cloud_sync.credential_next_id;
        self.cloud_sync
            .credential_queue
            .push_back(CloudCredentialTask {
                id,
                generation,
                library_stamp,
                profile_key,
                reason,
                action,
            });
        self.cloud_sync_pump_credential_queue(cx);
    }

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
                        CredentialOutcome::Read(vault.read(cx, key).await)
                    }
                    CloudCredentialAction::Write { key, link, target } => {
                        let result = match encode_credential(link, target) {
                            Ok(bytes) => vault.write(cx, key, CREDENTIAL_ACCOUNT, &bytes).await,
                            Err(error) => Err(error),
                        };
                        CredentialOutcome::Write(result)
                    }
                    CloudCredentialAction::Delete { key } => {
                        CredentialOutcome::Delete(vault.delete(cx, key).await)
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
        outcome: CredentialOutcome,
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
            CredentialOutcome::Read(result) => self.cloud_sync_finish_read(task, result, cx),
            CredentialOutcome::Write(result) => self.cloud_sync_finish_write(task, result, cx),
            CredentialOutcome::Delete(result) => self.cloud_sync_finish_delete(task, result, cx),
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
        let failure = match result {
            Ok(Some((account, bytes))) => match decode_credential(link, &account, &bytes) {
                Ok(credential) => {
                    let matches_profile = self
                        .cloud_sync
                        .profile
                        .as_ref()
                        .filter(|profile| profile.secure_store)
                        .is_some_and(|profile| {
                            Self::cloud_credential_service_from_profile(profile) == link.service
                        });
                    if !matches_profile {
                        CredentialFailure::Invalid
                    } else {
                        let target = credential.into_target(&link.service);
                        self.cloud_sync.mark_connected(target);
                        self.cloud_sync.credential_notice = None;
                        self.cloud_sync.credential_error = None;
                        self.cloud_sync.page = CloudSyncPage::Connected;
                        if let Some(profile) = self.cloud_sync.profile.as_mut() {
                            profile.clear_failure();
                        }
                        if let (Some(info), Some(profile)) = (
                            self.cloud_credential_library(),
                            self.cloud_sync.profile.as_ref(),
                        ) {
                            save_prefs_for(&info, Some(profile));
                        }
                        let auto = self
                            .cloud_sync
                            .profile
                            .as_ref()
                            .is_some_and(|profile| profile.auto_sync);
                        self.cloud_sync_push_session(auto, cx);
                        self.cloud_sync_request_status(cx);
                        self.cloud_sync_request_pending(cx);
                        if self.window_controls.settings_tab == Some(SettingsTab::CloudSync) {
                            if !self.cloud_sync.conflicts_loaded
                                && !self.cloud_sync.conflicts_pending
                            {
                                self.cloud_sync_request_conflicts(cx);
                            }
                        }
                        self.show_notice(
                            crate::i18n::t("已从系统安全存储恢复凭据并建立连接").to_string(),
                        );
                        return;
                    }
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

    fn cloud_sync_fail_restore_without_task(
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
        self.cloud_sync.credential_restoring = false;
        self.cloud_sync.active_target = None;
        if let Some(profile) = self.cloud_sync.profile.as_mut() {
            // 安全保存与自动同步意愿都不因一次读取失败被隐式改掉；
            // 只暂停本次会话连接，等重新输入凭据连接后恢复。
            profile.record_failure(
                CloudSyncErrorCategory::NeedsAuth,
                cloud_sync_now_ms(),
                None,
            );
        }
        if let Some(info) = self.cloud_credential_library() {
            save_prefs_for(&info, self.cloud_sync.profile.as_ref());
        }
        if self.cloud_sync.profile.is_some() {
            self.cloud_sync.page = CloudSyncPage::Connected;
        }
        self.cloud_sync_request_status(cx);
        self.cloud_sync_request_pending(cx);
        self.cloud_sync.credential_generation =
            self.cloud_sync.credential_generation.wrapping_add(1);
        self.cloud_sync.credential_notice = Some(message.clone());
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
            // 清理任务必须排在同键后续有效写入之前，否则会删掉刚保存的新凭据。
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
                    if profile.last_error == Some(CloudSyncErrorCategory::SecureStoreFailed) {
                        profile.clear_failure();
                    }
                }
                if let Some(info) = self.cloud_credential_library() {
                    save_prefs_for(&info, self.cloud_sync.profile.as_ref());
                }
                self.show_notice(crate::i18n::t("系统安全保存已开启").to_string());
            }
            Err(failure) => {
                let message = save_failure_text(failure);
                if let Some(profile) = self.cloud_sync.profile.as_mut() {
                    profile.secure_store = false;
                    profile.record_failure(
                        CloudSyncErrorCategory::SecureStoreFailed,
                        cloud_sync_now_ms(),
                        None,
                    );
                }
                if let Some(info) = self.cloud_credential_library() {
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
        let Some(info) = self.cloud_credential_library() else {
            return;
        };
        let Some(old) = old_profile.as_ref() else {
            return;
        };
        let old_service = Self::cloud_credential_service_from_profile(old);
        let new_service = CredentialService::from_target(target);
        if old_service != new_service
            && let Some(link) = self.cloud_credential_link_for(&info, old_service)
            && let Some(stamp) = self.cloud_sync_stamp()
        {
            self.cloud_sync_queue_detached_delete(link.key, stamp, cx);
        }
        self.cloud_sync_enable_secure_store_now(info, cx);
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
                if self.cloud_sync.profile.is_some() {
                    return;
                }
                self.cloud_sync.credential_deleting = false;
                if let Err(_failure) = result {
                    let message = delete_failure_text();
                    self.cloud_sync.credential_error = Some(message.clone());
                    self.show_notice(message);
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
