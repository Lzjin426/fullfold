//! 云同步：非空库合并暂存、三选模式与合并结果摘要。

use std::path::PathBuf;

use fullfold_core::CloudSyncMergeProgress;

use crate::app::media_notes_switch::LibrarySwitchPlan;
use crate::state::cloud_credentials::CredentialService;
use crate::state::cloud_sync::{
    CloudSyncMergeOutcome, CloudSyncPage, CloudSyncSyncMode, PendingCloudMergeReady,
    directory_allows_join, library_pref_key, plan_sync_mode, save_prefs_for,
    sanitize_error_message,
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
            if candidate == info.root {
                continue;
            }
            let available = !candidate.exists();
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
            || self.cloud_sync.merge_preview.is_some()
            || self.cloud_sync.pending_merge_ready.is_some()
        {
            return;
        }
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        if self.is_fake {
            return;
        }
        let Some(info) = self.lib.clone().filter(|_| !self.is_fake) else {
            return;
        };
        let Some(target) = self.cloud_sync.inspected_target.clone() else {
            self.cloud_sync.merge_error =
                Some(crate::i18n::t("请先检查云端目录后再开始合并").to_string());
            cx.notify();
            return;
        };
        let Some(inspection) = self.cloud_sync.inspection.clone() else {
            self.cloud_sync.merge_error =
                Some(crate::i18n::t("请先检查云端目录后再开始合并").to_string());
            cx.notify();
            return;
        };
        if !directory_allows_join(inspection.directory) {
            self.cloud_sync.merge_error =
                Some(crate::i18n::t("未找到云端图库，请返回检查目录或先创建云端图库").to_string());
            cx.notify();
            return;
        }
        if let Some(old_dest) = self.cloud_sync.merge_dest_root.take() {
            self.bg.send(Job::CloudSync(CloudJob::MergeDiscard {
                dest_root: old_dest,
            }));
        }
        let (dest_root, dest_name) = self.merge_destination_for_source();
        self.cloud_sync.merge_dest_root = Some(dest_root.clone());
        self.cloud_sync.merge_dest_name = dest_name.clone();
        self.cloud_sync.merge_target = Some(target.clone());
        self.cloud_sync.merge_preview = None;
        self.cloud_sync.merge_error = None;
        self.cloud_sync.merge_progress = Some(CloudSyncMergeProgress::DownloadingCloud {
            batches: 0,
            changes: 0,
        });
        self.cloud_sync.merge_apply_pending = false;
        self.cloud_sync.merge_preview_pending = true;
        self.cloud_sync.merge_preview_request_id =
            self.cloud_sync.merge_preview_request_id.wrapping_add(1);
        let request_id = self.cloud_sync.merge_preview_request_id;
        // 合并准备/等待三选期间关闭自动同步会话，避免对原库或新库自动上传。
        self.bg.send(Job::CloudSync(CloudJob::Disconnect {
            library_stamp: stamp.clone(),
        }));
        self.cloud_sync.page = CloudSyncPage::MergePreview;
        self.bg.send(Job::CloudSync(CloudJob::MergePreview {
            request_id,
            library_stamp: stamp,
            target,
            dest_root,
            dest_name,
        }));
        let _ = info;
        cx.notify();
    }

    pub(crate) fn cloud_sync_cancel_merge(&mut self, cx: &mut Context<Self>) {
        let dest_root = self.cloud_sync.merge_dest_root.clone();
        let pending_ready_dest = self
            .cloud_sync
            .pending_merge_ready
            .as_ref()
            .map(|ready| ready.dest_root.clone());
        let current_root = self.lib.as_ref().map(|info| info.root.clone());
        if self.cloud_sync.merge_preview_pending || self.cloud_sync.merge_apply_pending {
            self.bg.send(Job::CloudSync(CloudJob::MergeCancel));
            if let Some(dest) = dest_root.clone().or(pending_ready_dest.clone()) {
                self.bg.send(Job::CloudSync(CloudJob::MergeDiscard { dest_root: dest }));
            }
        } else if let Some(dest) = dest_root.clone().or(pending_ready_dest.clone()) {
            if current_root.as_ref() != Some(&dest) {
                self.bg.send(Job::CloudSync(CloudJob::MergeDiscard { dest_root: dest }));
            }
        }
        self.cloud_sync.pending_merge_ready = None;
        self.cloud_sync.merge_preview_request_id =
            self.cloud_sync.merge_preview_request_id.wrapping_add(1);
        self.cloud_sync.merge_preview = None;
        self.cloud_sync.merge_error = None;
        self.cloud_sync.merge_progress = None;
        self.cloud_sync.merge_preview_pending = false;
        self.cloud_sync.merge_apply_pending = false;
        self.cloud_sync.merge_dest_root = None;
        self.cloud_sync.merge_dest_name.clear();
        self.cloud_sync.merge_target = None;
        self.cloud_sync.page = CloudSyncPage::LocalChoice;
        cx.notify();
    }

    pub(crate) fn cloud_sync_start_merge_apply(&mut self, cx: &mut Context<Self>) {
        if self.cloud_sync.merge_apply_pending
            || self.cloud_sync.merge_preview_pending
            || self.cloud_sync.run.pending
            || self.cloud_sync.pending_merge_ready.is_some()
        {
            return;
        }
        let Some(dest_root) = self.cloud_sync.merge_dest_root.clone() else {
            return;
        };
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        if self.cloud_sync.merge_preview.is_none() || self.cloud_sync.merge_target.is_none() {
            return;
        }
        if let (Some(merge_target), Some(inspected)) = (
            self.cloud_sync.merge_target.as_ref(),
            self.cloud_sync.inspected_target.as_ref(),
        ) {
            if merge_target != inspected {
                self.cloud_sync.merge_error =
                    Some(crate::i18n::t("连接目标已变化，请重新预览合并").to_string());
                cx.notify();
                return;
            }
        }
        self.cloud_sync.merge_error = None;
        self.cloud_sync.merge_progress = Some(CloudSyncMergeProgress::ReadingLocal);
        self.cloud_sync.merge_apply_pending = true;
        self.cloud_sync.merge_preview_pending = false;
        self.cloud_sync.merge_preview_request_id =
            self.cloud_sync.merge_preview_request_id.wrapping_add(1);
        let request_id = self.cloud_sync.merge_preview_request_id;
        self.bg.send(Job::CloudSync(CloudJob::Disconnect {
            library_stamp: stamp.clone(),
        }));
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
        let old_profile = self.cloud_sync.profile.clone();
        let was_secure = old_profile
            .as_ref()
            .is_some_and(|profile| profile.secure_store);
        let old_service = old_profile.as_ref().map(|profile| {
            CredentialService::from_profile(
                profile.provider,
                &profile.endpoint,
                &profile.bucket,
                &profile.region,
                &profile.prefix,
            )
        });
        let plan = plan_sync_mode(mode, was_secure);
        let pending_ready = self.cloud_sync.pending_merge_ready.take();
        let merge_result = self
            .cloud_sync
            .merge_result
            .clone()
            .or_else(|| pending_ready.as_ref().map(|ready| ready.result.clone()));
        let mut prefs = old_profile.unwrap_or_default();
        prefs.apply_target_nonsecret(&target);
        prefs.auto_sync = plan.auto_sync;
        prefs.secure_store = plan.secure_store;
        prefs.clear_failure();
        if let Some(result) = merge_result.as_ref() {
            prefs.last_merge = Some(CloudSyncMergeOutcome::from_result(result));
        }
        save_prefs_for(&info, Some(&prefs));
        self.cloud_sync.enter_connected_after_mode(prefs, merge_result);
        self.cloud_sync.ensure_profile_key(library_pref_key(&info));
        if plan.write_secure {
            self.cloud_sync_enable_secure_store_now(info.clone(), cx);
        } else if plan.delete_secure {
            if let Some(service) = old_service {
                self.cloud_sync_disable_secure_store_with_service(info.clone(), service, cx);
            }
        }
        // 仅自动模式在选完后触发一次上传；手动只进入 Connected 等用户点击。
        self.cloud_sync_push_session(plan.trigger_sync, cx);
        self.cloud_sync_request_status(cx);
        self.cloud_sync_request_pending(cx);
        if plan.auto_sync && self.window_controls.settings_tab == Some(SettingsTab::CloudSync) {
            self.cloud_sync_request_conflicts(cx);
        }
        cx.notify();
    }

    pub(crate) fn cloud_sync_on_merge_prepared(
        &mut self,
        dest_root: PathBuf,
        result: fullfold_core::CloudSyncMergeResult,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.cloud_sync.merge_target.clone() else {
            self.bg.send(Job::CloudSync(CloudJob::MergeDiscard { dest_root }));
            self.cloud_sync_merge_prepare_failed(
                Some(crate::i18n::t("合并凭据已失效，请重新开始合并").to_string()),
                cx,
            );
            return;
        };
        if self.cloud_sync.merge_dest_root.as_ref() != Some(&dest_root) {
            self.bg.send(Job::CloudSync(CloudJob::MergeDiscard { dest_root }));
            self.cloud_sync_merge_prepare_failed(
                Some(crate::i18n::t("合并暂存位置不一致，已取消本次合并").to_string()),
                cx,
            );
            return;
        }
        let Some(info) = self.lib.clone().filter(|_| !self.is_fake) else {
            self.bg.send(Job::CloudSync(CloudJob::MergeDiscard { dest_root }));
            return;
        };
        let dest_name = self.cloud_sync.merge_dest_name.clone();
        // 切库前保留原库已加载的非敏感状态。
        if let Some(profile) = self.cloud_sync.profile.as_ref() {
            save_prefs_for(&info, Some(profile));
        }
        self.cloud_sync.pending_merge_ready = Some(PendingCloudMergeReady {
            target,
            dest_root: dest_root.clone(),
            dest_name,
            source_root: info.root.clone(),
            source_name: info.name.clone(),
            result,
        });
        self.cloud_sync.merge_apply_pending = false;
        self.cloud_sync.merge_progress = Some(CloudSyncMergeProgress::Prepared);
        self.cloud_sync.page = CloudSyncPage::MergePreparing;
        if let Some(stamp) = self.cloud_sync_stamp() {
            self.bg.send(Job::CloudSync(CloudJob::Disconnect {
                library_stamp: stamp,
            }));
        }
        let plan = self.request_library_switch(dest_root.clone(), cx);
        if let LibrarySwitchPlan::Blocked(reason) = plan {
            self.cloud_sync.pending_merge_ready = None;
            self.bg.send(Job::CloudSync(CloudJob::MergeDiscard { dest_root }));
            self.cloud_sync_merge_prepare_failed(Some(reason), cx);
            return;
        }
        cx.notify();
    }

    pub(crate) fn cloud_sync_merge_prepare_failed(
        &mut self,
        error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let mut discard_roots: Vec<PathBuf> = Vec::new();
        if let Some(ready) = self.cloud_sync.pending_merge_ready.take() {
            discard_roots.push(ready.dest_root);
        }
        if let Some(dest) = self.cloud_sync.merge_dest_root.take() {
            if !discard_roots.contains(&dest) {
                discard_roots.push(dest);
            }
        }
        let current_root = self.lib.as_ref().map(|info| info.root.clone());
        for dest_root in discard_roots {
            if current_root.as_ref() != Some(&dest_root) {
                self.bg.send(Job::CloudSync(CloudJob::MergeDiscard { dest_root }));
            }
        }
        self.cloud_sync.merge_apply_pending = false;
        self.cloud_sync.merge_preview_pending = false;
        self.cloud_sync.merge_progress = None;
        self.cloud_sync.merge_error = error;
        self.cloud_sync.merge_preview = None;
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
                self.bg.send(Job::CloudSync(CloudJob::MergeDiscard { dest_root }));
                self.cloud_sync.merge_dest_root = None;
                self.cloud_sync.merge_dest_name.clear();
                self.cloud_sync.merge_target = None;
                self.cloud_sync.merge_preview = None;
                self.cloud_sync.merge_error = None;
                self.cloud_sync.page = CloudSyncPage::LocalChoice;
            }
            Err(error) => {
                self.bg.send(Job::CloudSync(CloudJob::MergeDiscard { dest_root }));
                self.cloud_sync.merge_preview = None;
                self.cloud_sync.merge_error = Some(sanitize_error_message(&error));
                self.cloud_sync.merge_dest_root = None;
                self.cloud_sync.merge_dest_name.clear();
                self.cloud_sync.merge_target = None;
                self.cloud_sync.page = CloudSyncPage::LocalChoice;
            }
        }
        cx.notify();
    }
}
