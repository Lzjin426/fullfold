//! 云同步：重新连接、断开、更换连接账号。

use fullfold_core::{CloudSyncAction, CloudSyncProvider};

use crate::state::cloud_sync::{CloudSyncPage, save_prefs_for};
use crate::*;

impl AppView {
    pub(crate) fn cloud_sync_begin_reconnect(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = self.cloud_sync.profile.clone() else {
            return;
        };
        self.cloud_sync.page = CloudSyncPage::Form;
        self.cloud_sync.reconnect_mode = true;
        self.cloud_sync.reconnecting = false;
        self.cloud_sync.reconnect_confirm_secure = false;
        let root_prefix = profile.prefix.trim().is_empty();
        self.cloud_sync.provider = profile.provider;
        self.cloud_sync.endpoint = profile.endpoint;
        self.cloud_sync.bucket = profile.bucket;
        self.cloud_sync.region = profile.region;
        self.cloud_sync.prefix = profile.prefix;
        self.cloud_sync.advanced_open = true;
        self.cloud_sync.manual_location = true;
        self.cloud_sync.manual_exact_root =
            profile.provider == CloudSyncProvider::WebDav && root_prefix;
        self.cloud_sync.username.clear();
        self.cloud_sync.secret.clear();
        self.cloud_sync.session_token.clear();
        self.cloud_sync.run.error = None;
        if let Some(stamp) = self.cloud_sync_stamp() {
            // 填新凭据期间先停自动会话，避免继续用旧凭据联网。
            self.bg.send(Job::CloudSync(CloudJob::Disconnect {
                library_stamp: stamp,
            }));
        }
        self.cloud_sync_invalidate_form_checks();
        self.sync_cloud_sync_inputs(window, cx);
        cx.notify();
    }

    pub(crate) fn cloud_sync_cancel_reconnect_confirm(&mut self, cx: &mut Context<Self>) {
        self.cloud_sync.reconnect_confirm_secure = false;
        if !self.cloud_sync.run.pending {
            self.cloud_sync.run_target = None;
        }
        cx.notify();
    }

    pub(crate) fn cloud_sync_begin_reconnect_submit(&mut self, cx: &mut Context<Self>) {
        if self.cloud_sync.run.pending
            || self.cloud_sync.test.pending
            || self.cloud_sync.inspect_pending
        {
            return;
        }
        if self.cloud_sync.test.result != Some(Ok(())) {
            self.cloud_sync.run.error =
                Some(crate::i18n::t("请先完成只读连接测试").to_string());
            cx.notify();
            return;
        }
        let target = match self.cloud_sync.build_target() {
            Ok(target) => target,
            Err(key) => {
                self.cloud_sync.run.error = Some(crate::i18n::t(&key).to_string());
                cx.notify();
                return;
            }
        };
        let secure_store = self
            .cloud_sync
            .profile
            .as_ref()
            .is_some_and(|profile| profile.secure_store);
        if secure_store {
            self.cloud_sync.reconnect_confirm_secure = true;
            self.cloud_sync.run_target = Some(target);
            cx.notify();
            return;
        }
        self.cloud_sync.reconnecting = true;
        self.cloud_sync.run.error = None;
        self.cloud_sync_start_run(CloudSyncAction::SyncNow, Some(target), cx);
    }

    pub(crate) fn cloud_sync_confirm_reconnect_submit(&mut self, cx: &mut Context<Self>) {
        if !self.cloud_sync.reconnect_confirm_secure {
            return;
        }
        let Some(target) = self.cloud_sync.run_target.take() else {
            self.cloud_sync.reconnect_confirm_secure = false;
            cx.notify();
            return;
        };
        self.cloud_sync.reconnect_confirm_secure = false;
        self.cloud_sync.reconnecting = true;
        self.cloud_sync.run.error = None;
        self.cloud_sync_start_run(CloudSyncAction::SyncNow, Some(target), cx);
    }

    /// 断开连接：停止会话/删除系统凭据，保留两端内容与非敏感意愿；本会话显示断开页。
    pub(crate) fn cloud_sync_disconnect_from_panel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        let delete_key = self.cloud_sync_disconnect_delete_key();
        let auto_willing = self
            .cloud_sync
            .profile
            .as_ref()
            .is_some_and(|profile| profile.auto_sync);
        if let Some(info) = self.lib.clone().filter(|_| !self.is_fake) {
            let mut prefs = self.cloud_sync.profile.clone().unwrap_or_default();
            prefs.secure_store = false;
            prefs.auto_sync = auto_willing;
            prefs.clear_failure();
            self.cloud_sync.profile = Some(prefs.clone());
            save_prefs_for(&info, Some(&prefs));
        }
        self.bg.send(Job::CloudSync(CloudJob::Disconnect {
            library_stamp: stamp.clone(),
        }));
        self.cloud_sync.mark_disconnected();
        if let Some(key) = delete_key {
            self.cloud_sync_queue_detached_delete(key, stamp, cx);
        }
        self.sync_cloud_sync_inputs(window, cx);
        self.show_notice(
            crate::i18n::t("已断开连接，本机授权已移除；本机与云端内容保留").to_string(),
        );
        self.cloud_sync_request_status(cx);
        cx.notify();
    }

    fn cloud_sync_forget_connection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let stamp = self.cloud_sync_stamp();
        let delete_key = self.cloud_sync_disconnect_delete_key();
        if let Some(info) = self.lib.clone().filter(|_| !self.is_fake) {
            save_prefs_for(&info, None);
        }
        if let Some(stamp) = stamp {
            self.bg.send(Job::CloudSync(CloudJob::Disconnect {
                library_stamp: stamp.clone(),
            }));
            self.cloud_sync.clear_connection();
            if let Some(key) = delete_key {
                self.cloud_sync_queue_detached_delete(key, stamp, cx);
            }
        } else {
            self.cloud_sync.clear_connection();
        }
        self.cloud_sync.confirm_change_account = false;
        self.sync_cloud_sync_inputs(window, cx);
        self.cloud_sync_request_status(cx);
        cx.notify();
    }

    pub(crate) fn cloud_sync_choose_other_connection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cloud_sync_forget_connection(window, cx);
    }

    /// 「更换连接账号」确认：断开并移除本机 profile/prefs 与安全存储凭据，回到连接方式选择；
    /// 原图库内容、本地上传记录与云端内容均不动。
    pub(crate) fn cloud_sync_change_account_confirm(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cloud_sync.confirm_change_account = false;
        self.cloud_sync_forget_connection(window, cx);
        self.show_notice(
            crate::i18n::t("已更换连接账号：本机连接配置与授权已移除，图库内容保留").to_string(),
        );
        cx.notify();
    }

    pub(crate) fn cloud_sync_cancel_change_account(&mut self, cx: &mut Context<Self>) {
        self.cloud_sync.confirm_change_account = false;
        cx.notify();
    }
}
