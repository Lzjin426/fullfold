//! 云同步系统安全存储：启动恢复、显式授权保存与断开删除的入口。
//!
//! 所有系统调用只经 `App::{read,write,delete}_credentials`（或隔离替身）；本模块
//! 不打印、不记录任何凭据，回执一律校验代次、图库身份、目标绑定与当前 profile。

use crate::state::cloud_sync::{
    CloudCredentialAction, CloudCredentialReason, CloudCredentialTask, CloudSyncPrefs,
    cloud_sync_is_web_demo, library_pref_key, restore_from_secure_store, save_prefs_for,
};
use crate::app::cloud_sync_actions::cloud_sync_now_ms;
use crate::state::cloud_credentials::{
    CredentialFailure, CredentialLink, CredentialService, encode_credential,
    load_or_create_instance_id,
};
use crate::*;

pub(super) fn restore_failure_text(failure: CredentialFailure) -> String {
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

pub(super) fn save_failure_text(failure: CredentialFailure) -> String {
    let key = match failure {
        CredentialFailure::Denied => {
            "系统安全存储授权被拒绝，未能保存凭据；本次连接与自动同步仍可继续，稍后可重试开启系统安全保存。"
        }
        _ => "系统安全存储不可用，未能保存凭据；本次连接与自动同步仍可继续，稍后可重试开启系统安全保存。",
    };
    crate::i18n::t(key).to_string()
}

pub(super) fn delete_failure_text() -> String {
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
        !cloud_sync_is_web_demo()
            && !self.is_fake
            && !self.quiet_gallery_active()
            && self.lib.is_some()
            && self
                .cloud_sync
                .profile
                .as_ref()
                .is_some_and(|p| p.secure_store)
    }

    /// 启动或切库后：仅当显式允许安全保存且仍开启自动同步时读取一次，失败不循环重试。
    pub(crate) fn cloud_sync_begin_restore(&mut self, cx: &mut Context<Self>) {
        if self.cloud_sync.credential_restore_attempted || self.cloud_sync.credential_restoring {
            return;
        }
        let Some(info) = self.cloud_credential_library() else {
            return;
        };
        let Some(profile) = self.cloud_sync.profile.clone() else {
            return;
        };
        if !restore_from_secure_store(&profile) {
            return;
        }
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        self.cloud_sync.credential_restore_attempted = true;
        let service = Self::cloud_credential_service_from_profile(&profile);
        let Some(link) = self.cloud_credential_link_for(&info, service) else {
            self.cloud_sync_fail_restore_without_task(CredentialFailure::Unavailable, cx);
            return;
        };
        let profile_key = self
            .cloud_sync
            .profile_key
            .clone()
            .unwrap_or_else(|| library_pref_key(&info));
        self.cloud_sync.profile_key = Some(profile_key.clone());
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
        if cloud_sync_is_web_demo() {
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
            self.cloud_sync.confirm_action = None;
            self.cloud_sync.confirm_disconnect = false;
        } else {
            self.cloud_sync.confirm_disable_secure = false;
            self.cloud_sync_enable_secure_store(info, profile, cx);
        }
        cx.notify();
    }

    /// 供三选直接调用：允许系统安全保存（不改自动同步意愿）。
    pub(crate) fn cloud_sync_enable_secure_store_now(
        &mut self,
        info: LibraryInfo,
        cx: &mut Context<Self>,
    ) {
        if let Some(profile) = self.cloud_sync.profile.clone() {
            self.cloud_sync_enable_secure_store(info, profile, cx);
        }
    }

    /// 供「关闭安全保存」确认按钮直接调用：只删安全存储凭据，不影响连接与自动同步。
    pub(crate) fn cloud_sync_disable_secure_store_now(&mut self, cx: &mut Context<Self>) {
        self.cloud_sync.confirm_disable_secure = false;
        let Some(info) = self.cloud_credential_library() else {
            cx.notify();
            return;
        };
        let Some(profile) = self.cloud_sync.profile.clone() else {
            cx.notify();
            return;
        };
        let service = Self::cloud_credential_service_from_profile(&profile);
        self.cloud_sync_disable_secure_store_with_service(info, service, cx);
    }

    /// 三选切到仅本次/手动时按旧服务目标删除此前保存的安全存储凭据。
    pub(crate) fn cloud_sync_disable_secure_store_with_service(
        &mut self,
        info: LibraryInfo,
        service: CredentialService,
        cx: &mut Context<Self>,
    ) {
        if let Some(current) = self.cloud_sync.profile.as_mut() {
            current.secure_store = false;
        }
        save_prefs_for(&info, self.cloud_sync.profile.as_ref());
        self.cloud_sync.credential_generation =
            self.cloud_sync.credential_generation.wrapping_add(1);
        self.cloud_sync.credential_saving = false;
        self.cloud_sync.credential_notice = None;
        self.cloud_sync.credential_error = None;
        let link = self.cloud_credential_link_for(&info, service);
        let Some(link) = link else {
            self.cloud_sync.credential_error = Some(delete_failure_text());
            self.show_notice(
                crate::i18n::t("已关闭系统安全保存，未能定位本机保存的凭据").to_string(),
            );
            cx.notify();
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
        cx.notify();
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
        if CredentialService::from_target(&target)
            != Self::cloud_credential_service_from_profile(&profile)
        {
            self.cloud_sync.credential_error = Some(
                crate::i18n::t("当前连接目标与已保存配置不一致，请重新连接后再允许系统安全保存。")
                    .to_string(),
            );
            cx.notify();
            return;
        }
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        let service = Self::cloud_credential_service_from_profile(&profile);
        let mark_failed = |this: &mut Self, message: String| {
            this.cloud_sync
                .record_secure_store_failure(&message, cloud_sync_now_ms());
            save_prefs_for(&info, this.cloud_sync.profile.as_ref());
            this.cloud_sync.credential_saving = false;
            this.show_notice(this.cloud_sync.credential_error.clone().unwrap_or_default());
        };
        let Some(link) = self.cloud_credential_link_for(&info, service) else {
            let message = crate::i18n::t(
                "无法访问本机配置目录，不能写入系统安全存储；本次连接与自动同步仍可继续。",
            )
            .to_string();
            self.cloud_sync.credential_error = Some(message);
            mark_failed(self, self.cloud_sync.credential_error.clone().unwrap_or_default());
            cx.notify();
            return;
        };
        if let Err(failure) = encode_credential(&link, &target) {
            let message = save_failure_text(failure);
            self.cloud_sync.credential_error = Some(message);
            mark_failed(self, self.cloud_sync.credential_error.clone().unwrap_or_default());
            cx.notify();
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
        cx.notify();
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
}

#[path = "cloud_sync_credentials_tasks.rs"]
mod tasks;
