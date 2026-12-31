//! 设置 → 云同步：检查/待上传清单、合并暂存、同步方式三选、重新授权与断开。

use std::path::PathBuf;

use fullfold_core::{CloudSyncAction, CloudSyncMergeProgress, CloudSyncProvider, CloudSyncTarget};

use crate::state::cloud_sync::{
    CloudSyncErrorCategory, CloudSyncMergeOutcome, CloudSyncPage, CloudSyncPrefs,
    CloudSyncSyncMode, PendingCloudMergeReady, library_pref_key, save_prefs_for,
};
use crate::ui::settings_modal::SettingsTab;
use crate::*;

fn flow_now_ms() -> i64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

impl AppView {
    pub(crate) fn cloud_sync_request_pending(&mut self, cx: &mut Context<Self>) {
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        if self.is_fake {
            return;
        }
        self.cloud_sync.pending_list_request_id =
            self.cloud_sync.pending_list_request_id.wrapping_add(1);
        let request_id = self.cloud_sync.pending_list_request_id;
        self.cloud_sync.pending_list_pending = true;
        self.cloud_sync.pending_list_error = None;
        self.bg.send(Job::CloudSync(CloudJob::Pending {
            request_id,
            library_stamp: stamp,
            limit: 50,
        }));
        cx.notify();
    }

    /// 表单字段变化：作废测试与目录检查结果（输入框监听器统一调用）。
    pub(crate) fn cloud_sync_invalidate_form_checks(&mut self) {
        self.cloud_sync.test.result = None;
        self.cloud_sync.inspection = None;
        self.cloud_sync.local_summary = None;
        self.cloud_sync.inspect_error = None;
        self.cloud_sync.inspected_target = None;
        self.cloud_sync.confirm_action = None;
        self.cloud_sync.confirm_create = false;
        self.cloud_sync.confirm_join = false;
        self.cloud_sync.confirm_change_account = false;
        self.cloud_sync.reconnect_confirm_secure = false;
    }

    pub(crate) fn cloud_sync_start_provider(
        &mut self,
        provider: CloudSyncProvider,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cloud_sync.provider = provider;
        self.cloud_sync.endpoint.clear();
        self.cloud_sync.bucket.clear();
        self.cloud_sync.region = "auto".to_string();
        self.cloud_sync.prefix = "Fullfold".to_string();
        self.cloud_sync.username.clear();
        self.cloud_sync.secret.clear();
        self.cloud_sync.session_token.clear();
        self.cloud_sync.presets_open = false;
        self.cloud_sync.page = CloudSyncPage::Form;
        self.cloud_sync.reconnect_mode = false;
        self.cloud_sync.awaiting_sync_choice = false;
        self.cloud_sync.run.error = None;
        self.cloud_sync_invalidate_form_checks();
        self.sync_cloud_sync_inputs(window, cx);
        cx.notify();
    }

    pub(crate) fn cloud_sync_back_to_home(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cloud_sync_invalidate_form_checks();
        self.cloud_sync.test = crate::state::cloud_sync::CloudSyncTestUi {
            request_id: self.cloud_sync.test.request_id.wrapping_add(1),
            ..Default::default()
        };
        self.cloud_sync.merge_preview_pending = false;
        self.cloud_sync.merge_apply_pending = false;
        self.cloud_sync.presets_open = false;
        self.cloud_sync.reconnect_mode = false;
        self.cloud_sync.reconnecting = false;
        self.cloud_sync.page = CloudSyncPage::Home;
        self.cloud_sync.username.clear();
        self.cloud_sync.secret.clear();
        self.cloud_sync.session_token.clear();
        self.sync_cloud_sync_inputs(window, cx);
        cx.notify();
    }

    pub(crate) fn cloud_sync_back_from_form(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.cloud_sync.reconnect_mode {
            self.cloud_sync.reconnect_mode = false;
            self.cloud_sync.reconnecting = false;
            self.cloud_sync.reconnect_confirm_secure = false;
            self.cloud_sync.run.error = None;
            if let Some(profile) = self.cloud_sync.profile.clone() {
                self.cloud_sync.provider = profile.provider;
                self.cloud_sync.endpoint = profile.endpoint;
                self.cloud_sync.bucket = profile.bucket;
                self.cloud_sync.region = profile.region;
                self.cloud_sync.prefix = profile.prefix;
                self.cloud_sync.page = CloudSyncPage::Connected;
            } else {
                self.cloud_sync.page = CloudSyncPage::Home;
            }
            self.cloud_sync_invalidate_form_checks();
            self.sync_cloud_sync_inputs(window, cx);
            cx.notify();
            return;
        }
        self.cloud_sync_back_to_home(window, cx);
    }

    /// 表单底部按钮：未测试/失败时测试连接；测试成功且已通过只读检查前先检查云端。
    pub(crate) fn cloud_sync_primary_form_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.cloud_sync.test.pending || self.cloud_sync.run.pending || self.cloud_sync.inspect_pending {
            return;
        }
        if self.cloud_sync.reconnect_mode {
            match self.cloud_sync.test.result.clone() {
                Some(Ok(())) => self.cloud_sync_begin_reconnect_submit(cx),
                _ => self.cloud_sync_test_connection(cx),
            }
            return;
        }
        match self.cloud_sync.test.result.clone() {
            Some(Ok(())) => self.cloud_sync_begin_inspect(window, cx),
            _ => self.cloud_sync_test_connection(cx),
        }
    }

    pub(crate) fn cloud_sync_begin_inspect(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        if self.is_fake || self.cloud_sync.inspect_pending || self.cloud_sync.run.pending {
            return;
        }
        let target = match self.cloud_sync.build_target() {
            Ok(target) => target,
            Err(key) => {
                self.cloud_sync.inspect_error = Some(crate::i18n::t(key).to_string());
                cx.notify();
                return;
            }
        };
        self.cloud_sync.inspect_pending = true;
        self.cloud_sync.inspect_request_id = self.cloud_sync.inspect_request_id.wrapping_add(1);
        let request_id = self.cloud_sync.inspect_request_id;
        self.cloud_sync.inspection = None;
        self.cloud_sync.local_summary = None;
        self.cloud_sync.inspect_error = None;
        self.cloud_sync.inspected_target = Some(target.clone());
        self.bg.send(Job::CloudSync(CloudJob::Inspect {
            request_id,
            library_stamp: stamp,
            target,
        }));
        cx.notify();
    }

    pub(crate) fn cloud_sync_choose_back(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cloud_sync_invalidate_form_checks();
        self.cloud_sync.page = CloudSyncPage::Form;
        self.sync_cloud_sync_inputs(window, cx);
        cx.notify();
    }

    fn inspected_target_or_build(&self) -> Option<CloudSyncTarget> {
        self.cloud_sync
            .inspected_target
            .clone()
            .or_else(|| self.cloud_sync.build_target().ok())
    }

    pub(crate) fn cloud_sync_choose_join(&mut self, cx: &mut Context<Self>) {
        let Some(inspection) = self.cloud_sync.inspection.clone() else {
            return;
        };
        if inspection.directory != fullfold_core::CloudSyncDirectoryState::LibraryExists {
            self.cloud_sync.run.error = Some(
                crate::i18n::t("未找到云端图库，第一台请创建或检查目录/账号").to_string(),
            );
            cx.notify();
            return;
        }
        self.cloud_sync.run.error = None;
        let summary = self.cloud_sync.local_summary.clone().unwrap_or_default();
        if summary.active_items == 0 && summary.trashed_items == 0 && !summary.has_config {
            self.cloud_sync.confirm_join = false;
            self.cloud_sync.page = CloudSyncPage::JoinConfirm;
        } else {
            self.cloud_sync.confirm_join = false;
            self.cloud_sync.merge_error = None;
            self.cloud_sync.page = CloudSyncPage::LocalChoice;
        }
        cx.notify();
    }

    pub(crate) fn cloud_sync_choose_create_begin(&mut self, cx: &mut Context<Self>) {
        let Some(inspection) = self.cloud_sync.inspection.clone() else {
            return;
        };
        match inspection.directory {
            fullfold_core::CloudSyncDirectoryState::LibraryExists => {
                self.cloud_sync.inspect_error = Some(
                    crate::i18n::t("当前目录已有云端图库，请更换独立目录；不会覆盖已有图库")
                        .to_string(),
                );
            }
            fullfold_core::CloudSyncDirectoryState::Occupied => {
                self.cloud_sync.inspect_error = Some(
                    crate::i18n::t("目录或对象前缀已有文件占用，请更换独立目录")
                        .to_string(),
                );
            }
            fullfold_core::CloudSyncDirectoryState::Missing
            | fullfold_core::CloudSyncDirectoryState::Empty => {
                self.cloud_sync.inspect_error = None;
                self.cloud_sync.confirm_create = true;
            }
        }
        cx.notify();
    }

    pub(crate) fn cloud_sync_cancel_create_confirm(&mut self, cx: &mut Context<Self>) {
        self.cloud_sync.confirm_create = false;
        cx.notify();
    }

    pub(crate) fn cloud_sync_confirm_create_run(&mut self, cx: &mut Context<Self>) {
        if self.cloud_sync.run.pending || self.cloud_sync.test.pending {
            return;
        }
        let target = match self.cloud_sync.build_target() {
            Ok(target) => target,
            Err(key) => {
                self.cloud_sync.run.error = Some(crate::i18n::t(key).to_string());
                self.cloud_sync.confirm_create = false;
                self.cloud_sync.page = CloudSyncPage::Form;
                cx.notify();
                return;
            }
        };
        self.cloud_sync.confirm_create = false;
        self.cloud_sync.run.error = None;
        self.cloud_sync_start_run(CloudSyncAction::Create, Some(target), cx);
    }

    pub(crate) fn cloud_sync_cancel_join_confirm(&mut self, cx: &mut Context<Self>) {
        self.cloud_sync.confirm_join = false;
        self.cloud_sync.page = CloudSyncPage::ChooseLibrary;
        cx.notify();
    }

    pub(crate) fn cloud_sync_confirm_join_run(&mut self, cx: &mut Context<Self>) {
        if self.cloud_sync.run.pending || self.cloud_sync.test.pending {
            return;
        }
        let target = match self.cloud_sync.build_target() {
            Ok(target) => target,
            Err(key) => {
                self.cloud_sync.run.error = Some(crate::i18n::t(key).to_string());
                self.cloud_sync.confirm_join = false;
                self.cloud_sync.page = CloudSyncPage::Form;
                cx.notify();
                return;
            }
        };
        self.cloud_sync.confirm_join = false;
        self.cloud_sync.run.error = None;
        self.cloud_sync_start_run(CloudSyncAction::Join, Some(target), cx);
    }

    pub(crate) fn cloud_sync_choose_no_merge(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.inspected_target_or_build() else {
            return;
        };
        self.pending_cloud_join = Some(target);
        self.pending_cloud_join_root = None;
        self.open_cloud_download_welcome(cx);
        let _ = window;
        cx.notify();
    }

    fn merge_destination_for_source(&self) -> (PathBuf, String) {
        let Some(info) = self.lib.as_ref() else {
            return (
                std::env::temp_dir().join("Fullfold-merge"),
                "合并图库".to_string(),
            );
        };
        let raw_name = info.name.trim();
        let safe_name: String = raw_name
            .chars()
            .map(|ch| if matches!(ch, '/' | '\\' | ':' | '\0') { ' ' } else { ch })
            .collect::<String>()
            .trim()
            .to_string();
        let base_name = if safe_name.is_empty() {
            "合并图库".to_string()
        } else {
            format!("{safe_name}（合并）")
        };
        let parent = info
            .root
            .parent()
            .map(PathBuf::from)
            .filter(|parent| parent.is_dir())
            .or_else(crate::platform::caps::documents_dir)
            .unwrap_or_else(|| info.root.clone());
        for index in 0..100usize {
            let name = if index == 0 {
                base_name.clone()
            } else {
                format!("{base_name} {}", index + 1)
            };
            let candidate = parent.join(&name);
            let available = !candidate.exists()
                || (candidate.is_dir()
                    && std::fs::read_dir(&candidate)
                        .map(|mut entries| entries.next().is_none())
                        .unwrap_or(false));
            if available {
                return (candidate, name);
            }
        }
        let fallback = format!("{base_name}-{}", flow_now_ms());
        (parent.join(&fallback), fallback)
    }

    pub(crate) fn cloud_sync_start_merge_preview(&mut self, cx: &mut Context<Self>) {
        if self.cloud_sync.run.pending
            || self.cloud_sync.merge_preview_pending
            || self.cloud_sync.merge_apply_pending
        {
            return;
        }
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        let Some(target) = self.inspected_target_or_build() else {
            return;
        };
        if self.cloud_sync.inspection.as_ref().is_some_and(|inspection| {
            inspection.directory != fullfold_core::CloudSyncDirectoryState::LibraryExists
        }) {
            self.cloud_sync.merge_error =
                Some(crate::i18n::t("未找到云端图库，请返回检查目录或先创建云端图库").to_string());
            cx.notify();
            return;
        }
        let (dest_root, dest_name) = self.merge_destination_for_source();
        self.cloud_sync.merge_dest_root = Some(dest_root.clone());
        self.cloud_sync.merge_dest_name = dest_name.clone();
        self.cloud_sync.merge_target = Some(target.clone());
        self.cloud_sync.merge_preview = None;
        self.cloud_sync.merge_error = None;
        self.cloud_sync.merge_progress = None;
        self.cloud_sync.merge_apply_pending = false;
        self.cloud_sync.merge_preview_pending = true;
        self.cloud_sync.merge_preview_request_id =
            self.cloud_sync.merge_preview_request_id.wrapping_add(1);
        let request_id = self.cloud_sync.merge_preview_request_id;
        self.cloud_sync.page = CloudSyncPage::MergePreview;
        self.bg.send(Job::CloudSync(CloudJob::MergePreview {
            request_id,
            library_stamp: stamp,
            target,
            dest_root,
            dest_name,
        }));
        cx.notify();
    }

    pub(crate) fn cloud_sync_cancel_merge(&mut self, cx: &mut Context<Self>) {
        if self.cloud_sync.merge_preview_pending || self.cloud_sync.merge_apply_pending {
            self.bg.send(Job::CloudSync(CloudJob::MergeCancel));
            self.cloud_sync.merge_progress = None;
            cx.notify();
            return;
        }
        if let Some(dest_root) = self.cloud_sync.merge_dest_root.take() {
            self.bg.send(Job::CloudSync(CloudJob::MergeDiscard { dest_root }));
        }
        self.cloud_sync.merge_preview = None;
        self.cloud_sync.merge_error = None;
        self.cloud_sync.merge_progress = None;
        self.cloud_sync.merge_preview_pending = false;
        self.cloud_sync.merge_apply_pending = false;
        self.cloud_sync.merge_dest_name.clear();
        self.cloud_sync.merge_target = None;
        self.cloud_sync.page = CloudSyncPage::LocalChoice;
        cx.notify();
    }

    pub(crate) fn cloud_sync_start_merge_apply(&mut self, cx: &mut Context<Self>) {
        if self.cloud_sync.merge_apply_pending || self.cloud_sync.merge_preview_pending {
            return;
        }
        let Some(dest_root) = self.cloud_sync.merge_dest_root.clone() else {
            return;
        };
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        if self.cloud_sync.merge_preview.is_none() {
            return;
        }
        self.cloud_sync.merge_error = None;
        self.cloud_sync.merge_progress = Some(CloudSyncMergeProgress::ReadingLocal);
        self.cloud_sync.merge_apply_pending = true;
        self.cloud_sync.merge_preview_pending = false;
        self.cloud_sync.merge_preview_request_id =
            self.cloud_sync.merge_preview_request_id.wrapping_add(1);
        let request_id = self.cloud_sync.merge_preview_request_id;
        self.cloud_sync.page = CloudSyncPage::MergePreparing;
        self.bg.send(Job::CloudSync(CloudJob::MergeApply {
            request_id,
            library_stamp: stamp,
            dest_root,
        }));
        cx.notify();
    }

    /// 连接成功后的三选：保持连接并自动同步 / 仅本次自动同步 / 手动同步。
    pub(crate) fn cloud_sync_apply_sync_mode(
        &mut self,
        mode: CloudSyncSyncMode,
        cx: &mut Context<Self>,
    ) {
        let Some(info) = self.lib.clone().filter(|_| !self.is_fake) else {
            return;
        };
        let Some(target) = self.cloud_sync.active_target.clone() else {
            self.show_notice(crate::i18n::t("请先重新输入凭据连接云端").to_string());
            return;
        };
        let mut prefs = self.cloud_sync.profile.clone().unwrap_or_default();
        let was_secure = prefs.secure_store;
        prefs.apply_target_nonsecret(&target);
        prefs.auto_sync = mode != CloudSyncSyncMode::Manual;
        prefs.secure_store = mode == CloudSyncSyncMode::AutoWithSecure;
        prefs.clear_failure();
        if let Some(result) = self.cloud_sync.merge_result.clone() {
            prefs.last_merge = Some(CloudSyncMergeOutcome::from_result(&result));
        }
        save_prefs_for(&info, Some(&prefs));
        self.cloud_sync.provider = prefs.provider;
        self.cloud_sync.endpoint = prefs.endpoint.clone();
        self.cloud_sync.bucket = prefs.bucket.clone();
        self.cloud_sync.region = prefs.region.clone();
        self.cloud_sync.prefix = prefs.prefix.clone();
        self.cloud_sync.profile = Some(prefs.clone());
        self.cloud_sync.ensure_profile_key(library_pref_key(&info));
        self.cloud_sync.awaiting_sync_choice = false;
        self.cloud_sync.sync_choice_is_merge = false;
        self.cloud_sync.merge_result = None;
        self.cloud_sync.page = CloudSyncPage::Connected;
        self.cloud_sync.confirm_action = None;
        self.cloud_sync.confirm_disconnect = false;
        self.cloud_sync.confirm_create = false;
        self.cloud_sync.confirm_join = false;
        if mode == CloudSyncSyncMode::AutoWithSecure {
            self.cloud_sync_enable_secure_store_now(info.clone(), cx);
        } else if was_secure {
            self.cloud_sync_disable_secure_store_now(info.clone(), cx);
        }
        self.cloud_sync_push_session(prefs.auto_sync, cx);
        self.cloud_sync_request_status(cx);
        self.cloud_sync_request_pending(cx);
        if prefs.auto_sync {
            self.cloud_sync_request_conflicts(cx);
        }
        cx.notify();
    }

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
        self.cloud_sync.provider = profile.provider;
        self.cloud_sync.endpoint = profile.endpoint;
        self.cloud_sync.bucket = profile.bucket;
        self.cloud_sync.region = profile.region;
        self.cloud_sync.prefix = profile.prefix;
        self.cloud_sync.username.clear();
        self.cloud_sync.secret.clear();
        self.cloud_sync.session_token.clear();
        self.cloud_sync.run.error = None;
        self.cloud_sync_invalidate_form_checks();
        self.sync_cloud_sync_inputs(window, cx);
        cx.notify();
    }

    pub(crate) fn cloud_sync_cancel_reconnect_confirm(&mut self, cx: &mut Context<Self>) {
        self.cloud_sync.reconnect_confirm_secure = false;
        cx.notify();
    }

    pub(crate) fn cloud_sync_begin_reconnect_submit(&mut self, cx: &mut Context<Self>) {
        if self.cloud_sync.run.pending || self.cloud_sync.test.pending {
            return;
        }
        let target = match self.cloud_sync.build_target() {
            Ok(target) => target,
            Err(key) => {
                self.cloud_sync.run.error = Some(crate::i18n::t(key).to_string());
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
        let Some(target) = self.cloud_sync.run_target.take() else {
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

    pub(crate) fn cloud_sync_choose_other_connection(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(info) = self.lib.clone().filter(|_| !self.is_fake) {
            save_prefs_for(&info, None);
        }
        self.cloud_sync.clear_connection();
        self.sync_cloud_sync_inputs(window, cx);
        self.cloud_sync_request_status(cx);
        cx.notify();
    }

    pub(crate) fn cloud_sync_on_merge_prepared(
        &mut self,
        dest_root: PathBuf,
        result: fullfold_core::CloudSyncMergeResult,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.cloud_sync.merge_target.clone() else {
            self.cloud_sync.merge_apply_pending = false;
            self.cloud_sync.merge_error =
                Some(crate::i18n::t("合并凭据已失效，请重新开始合并").to_string());
            self.cloud_sync.page = CloudSyncPage::LocalChoice;
            cx.notify();
            return;
        };
        let Some(info) = self.lib.clone().filter(|_| !self.is_fake) else {
            return;
        };
        let dest_name = self.cloud_sync.merge_dest_name.clone();
        self.cloud_sync.pending_merge_ready = Some(PendingCloudMergeReady {
            target,
            dest_root: dest_root.clone(),
            dest_name,
            source_root: info.root.clone(),
            source_name: info.name.clone(),
            result,
        });
        self.cloud_sync.merge_apply_pending = false;
        self.cloud_sync.page = CloudSyncPage::MergePreparing;
        self.request_library_switch(dest_root, cx);
    }

    pub(crate) fn cloud_sync_merge_prepare_failed(
        &mut self,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.cloud_sync.merge_apply_pending = false;
        self.cloud_sync.merge_preview_pending = false;
        self.cloud_sync.merge_progress = None;
        self.cloud_sync.merge_error = error;
        self.cloud_sync.merge_preview = None;
        self.cloud_sync.merge_dest_root = None;
        self.cloud_sync.merge_dest_name.clear();
        self.cloud_sync.merge_target = None;
        self.cloud_sync.page = CloudSyncPage::LocalChoice;
        cx.notify();
    }

    pub(crate) fn cloud_sync_handle_merge_preview_done(
        &mut self,
        request_id: u64,
        dest_root: PathBuf,
        dest_name: String,
        result: std::result::Result<fullfold_core::CloudSyncMergePreview, String>,
        cx: &mut Context<Self>,
    ) {
        if request_id != self.cloud_sync.merge_preview_request_id {
            return;
        }
        self.cloud_sync.merge_preview_pending = false;
        self.cloud_sync.merge_progress = None;
        match result {
            Ok(preview) => {
                self.cloud_sync.merge_preview = Some(preview);
                self.cloud_sync.merge_error = None;
                self.cloud_sync.merge_dest_root = Some(dest_root);
                self.cloud_sync.merge_dest_name = dest_name;
                self.cloud_sync.page = CloudSyncPage::MergePreview;
            }
            Err(error) if error.contains("取消") || error.to_ascii_lowercase().contains("cancel") => {
                self.cloud_sync.merge_dest_root = None;
                self.cloud_sync.merge_dest_name.clear();
                self.cloud_sync.merge_target = None;
                self.cloud_sync.merge_preview = None;
                self.cloud_sync.merge_error = None;
                self.cloud_sync.page = CloudSyncPage::LocalChoice;
            }
            Err(error) => {
                self.cloud_sync.merge_preview = None;
                self.cloud_sync.merge_error = Some(error);
                self.cloud_sync.merge_dest_root = None;
                self.cloud_sync.merge_dest_name.clear();
                self.cloud_sync.merge_target = None;
                self.cloud_sync.page = CloudSyncPage::MergePreview;
            }
        }
        cx.notify();
    }

    // 保留未使用提示函数引用，避免删除偏好序列化辅助时丢失导入检查。
    #[allow(dead_code)]
    fn _category(_: CloudSyncErrorCategory) {}
}
