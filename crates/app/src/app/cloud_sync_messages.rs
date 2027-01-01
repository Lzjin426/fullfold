//! 云同步后台回包处理（从 `cloud_sync_actions.rs` 拆出保持体量红线）。

use super::{cloud_sync_now_ms, cloud_sync_sanitize_error};
use crate::state::cloud_sync::{
    CloudSyncErrorCategory, CloudSyncMergeOutcome, CloudSyncPage, CloudSyncPrefs,
    directory_allows_create, directory_allows_join, join_nonempty_library_guidance,
    join_nonempty_library_page, library_pref_key, save_prefs_for, sanitize_error_message,
};
use crate::ui::settings_modal::SettingsTab;
use crate::*;
use fullfold_core::{CloudSyncAction, CloudSyncErrorKind, CloudSyncTarget};

fn fallback_category(error_kind: Option<CloudSyncErrorKind>, error: &str) -> CloudSyncErrorCategory {
    let category = error_kind
        .map(CloudSyncErrorCategory::from_core)
        .unwrap_or(CloudSyncErrorCategory::Unknown);
    if category == CloudSyncErrorCategory::Unknown
        && (error.contains("隔离")
            || error.contains("超限")
            || error.contains("超预算")
            || error.contains("超出"))
    {
        return CloudSyncErrorCategory::Blocked;
    }
    category
}

impl AppView {
    /// 进入三选（普通新建/加入连接成功后必须停在 SyncChoice，不静默开自动或写凭据）。
    fn cloud_sync_enter_sync_choice(&mut self, cx: &mut Context<Self>) {
        self.cloud_sync.awaiting_sync_choice = true;
        self.cloud_sync.sync_choice_is_merge = false;
        self.cloud_sync.confirm_create = false;
        self.cloud_sync.confirm_join = false;
        self.cloud_sync.reconnect_mode = false;
        self.cloud_sync.reconnecting = false;
        self.cloud_sync.page = CloudSyncPage::SyncChoice;
        self.cloud_sync_push_session(false, cx);
    }

    fn cloud_sync_record_failure_for_target(
        &mut self,
        category: CloudSyncErrorCategory,
        message: &str,
        now: i64,
        retry_after_until: Option<i64>,
        target: Option<&CloudSyncTarget>,
        update_target_nonsecret: bool,
    ) {
        let sanitized = cloud_sync_sanitize_error(message, target);
        if self.cloud_sync.profile.is_none() {
            if let Some(target) = target {
                let mut prefs = CloudSyncPrefs::default();
                prefs.apply_target_nonsecret(target);
                self.cloud_sync.profile = Some(prefs);
            }
        }
        if update_target_nonsecret
            && let (Some(profile), Some(target)) =
                (self.cloud_sync.profile.as_mut(), target)
        {
            profile.apply_target_nonsecret(target);
        }
        if let Some(profile) = self.cloud_sync.profile.as_mut() {
            profile.record_failure(category, &sanitized, now, retry_after_until);
        }
        if let Some(info) = self.lib.clone().filter(|_| !self.is_fake) {
            if self.cloud_sync.profile_key.is_none() {
                self.cloud_sync.profile_key = Some(library_pref_key(&info));
            }
            if let Some(profile) = self.cloud_sync.profile.as_ref() {
                save_prefs_for(&info, Some(profile));
            }
        }
    }

    pub(crate) fn handle_cloud_sync_message(
        &mut self,
        msg: Msg,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(current_stamp) = self.cloud_sync_stamp() else {
            return;
        };
        match msg {
            Msg::CloudSyncStatusDone {
                request_id,
                library_stamp,
                result,
            } => {
                if library_stamp != current_stamp || request_id != self.cloud_sync.status_request_id
                {
                    return;
                }
                self.cloud_sync.status_pending = false;
                if let Ok(status) = result {
                    let previous_pending = self.cloud_sync.status.pending_changes;
                    self.cloud_sync.status = status.clone();
                    self.cloud_sync.status_loaded = true;
                    let blocked_changed = self
                        .cloud_sync
                        .profile
                        .as_mut()
                        .is_some_and(|profile| {
                            profile.reconcile_blocked_status(
                                status.enabled,
                                status.blocked_changes,
                                cloud_sync_now_ms(),
                            )
                        });
                    if blocked_changed
                        && let Some(info) = self.lib.clone().filter(|_| !self.is_fake)
                    {
                        save_prefs_for(&info, self.cloud_sync.profile.as_ref());
                    }
                    if !self.cloud_sync.pending_list_pending
                        && status.pending_changes != previous_pending
                    {
                        self.cloud_sync_request_pending(cx);
                    }
                }
            }
            Msg::CloudSyncTestDone {
                request_id,
                library_stamp,
                result,
            } => {
                if library_stamp != current_stamp || request_id != self.cloud_sync.test.request_id {
                    return;
                }
                let inspect = self.cloud_sync.test.finish(
                    result.map_err(|error| sanitize_error_message(&error)),
                );
                if inspect
                    && self.cloud_sync.page == CloudSyncPage::Form
                    && !self.cloud_sync.reconnect_mode
                {
                    self.cloud_sync_begin_inspect(cx);
                }
            }
            Msg::CloudSyncInspectDone {
                request_id,
                library_stamp,
                result,
            } => {
                if library_stamp != current_stamp
                    || request_id != self.cloud_sync.inspect_request_id
                {
                    return;
                }
                self.cloud_sync.inspect_pending = false;
                match result {
                    Ok((inspection, local)) => {
                        self.cloud_sync.inspection = Some(inspection);
                        self.cloud_sync.local_summary = Some(local);
                        self.cloud_sync.inspect_error = None;
                        self.cloud_sync.confirm_create = false;
                        self.cloud_sync.confirm_join = false;
                        self.cloud_sync.page = CloudSyncPage::ChooseLibrary;
                    }
                    Err(error) => {
                        self.cloud_sync.inspection = None;
                        self.cloud_sync.inspected_target = None;
                        self.cloud_sync.confirm_create = false;
                        self.cloud_sync.confirm_join = false;
                        self.cloud_sync.inspect_error = Some(sanitize_error_message(&error));
                        self.cloud_sync.page = CloudSyncPage::Form;
                    }
                }
            }
            Msg::CloudSyncLocalSummaryDone {
                request_id,
                library_stamp,
                result,
            } => {
                if library_stamp != current_stamp
                    || request_id != self.cloud_sync.local_summary_request_id
                {
                    return;
                }
                if let Ok(local) = result {
                    self.cloud_sync.local_summary = Some(local);
                    cx.notify();
                }
            }
            Msg::CloudSyncPendingDone {
                request_id,
                library_stamp,
                result,
            } => {
                if library_stamp != current_stamp
                    || request_id != self.cloud_sync.pending_list_request_id
                {
                    return;
                }
                self.cloud_sync.pending_list_pending = false;
                match result {
                    Ok(list) => {
                        self.cloud_sync.pending_list = list;
                        self.cloud_sync.pending_list_error = None;
                    }
                    Err(error) => {
                        self.cloud_sync.pending_list_error =
                            Some(sanitize_error_message(&error));
                    }
                }
            }
            Msg::CloudSyncMergeProgress {
                request_id,
                library_stamp,
                progress,
            } => {
                if library_stamp != current_stamp
                    || request_id != self.cloud_sync.merge_preview_request_id
                {
                    return;
                }
                if self.cloud_sync.merge_preview_pending || self.cloud_sync.merge_apply_pending {
                    self.cloud_sync.merge_progress = Some(progress);
                }
            }
            Msg::CloudSyncMergePreviewDone {
                request_id,
                library_stamp,
                dest_root,
                dest_name,
                result,
            } => {
                if library_stamp != current_stamp {
                    return;
                }
                self.cloud_sync_handle_merge_preview_done(
                    request_id, dest_root, dest_name, result, cx,
                );
            }
            Msg::CloudSyncMergeApplyDone {
                request_id,
                library_stamp,
                dest_root,
                result,
            } => {
                if library_stamp != current_stamp
                    || request_id != self.cloud_sync.merge_preview_request_id
                {
                    return;
                }
                match result {
                    Ok(result) => self.cloud_sync_on_merge_prepared(dest_root, result, cx),
                    Err(error)
                        if error.contains("取消")
                            || error.to_ascii_lowercase().contains("cancel") =>
                    {
                        self.cloud_sync_merge_prepare_failed(None, cx);
                    }
                    Err(error) => {
                        self.cloud_sync_merge_prepare_failed(
                            Some(sanitize_error_message(&error)),
                            cx,
                        );
                    }
                }
            }
            Msg::CloudSyncProgress {
                library_stamp,
                request_id,
                auto,
                progress,
                at,
            } => {
                if library_stamp != current_stamp {
                    return;
                }
                if auto && (self.cloud_sync.awaiting_sync_choice
                    || !self.cloud_sync.profile.as_ref().is_some_and(|profile| profile.auto_sync))
                {
                    return;
                }
                let Some(fresh_auto_run) = self.cloud_sync.run.receive_progress(request_id, auto, progress, at) else {
                    return;
                };
                if fresh_auto_run {
                    let now = cloud_sync_now_ms();
                    if let Some(profile) = self.cloud_sync.profile.as_mut() {
                        profile.record_attempt(now);
                    }
                    if let (Some(info), Some(profile)) = (
                        self.lib.clone().filter(|_| !self.is_fake),
                        self.cloud_sync.profile.as_ref(),
                    ) {
                        save_prefs_for(&info, Some(profile));
                    }
                }
            }
            Msg::CloudSyncRunDone {
                request_id,
                library_stamp,
                library_id,
                action,
                auto,
                retry,
                auth_failed,
                error_kind,
                retry_after_ms,
                result,
            } => {
                if library_stamp != current_stamp {
                    return;
                }
                if auto {
                    if self.cloud_sync.awaiting_sync_choice
                        || !self
                            .cloud_sync
                            .profile
                            .as_ref()
                            .is_some_and(|profile| profile.auto_sync)
                    {
                        return;
                    }
                    if self.cloud_sync.run.pending && !self.cloud_sync.run.auto {
                        return;
                    }
                } else if request_id != Some(self.cloud_sync.run.request_id)
                    || self.cloud_sync.run.auto
                {
                    return;
                }
                self.cloud_sync_handle_run_done(
                    library_stamp,
                    library_id,
                    action,
                    auto,
                    retry,
                    auth_failed,
                    error_kind,
                    retry_after_ms,
                    result,
                    cx,
                );
            }
            Msg::CloudSyncConflictsDone {
                request_id,
                library_stamp,
                result,
            } => {
                if library_stamp != current_stamp
                    || request_id != self.cloud_sync.conflicts_request_id
                {
                    return;
                }
                self.cloud_sync.conflicts_pending = false;
                match result {
                    Ok(conflicts) => {
                        self.cloud_sync.conflicts = conflicts;
                        self.cloud_sync.conflicts_error = None;
                        self.cloud_sync.conflicts_loaded = true;
                    }
                    Err(error) => {
                        self.cloud_sync.conflicts_error =
                            Some(sanitize_error_message(&error));
                    }
                }
            }
            Msg::CloudSyncConflictBodyDone {
                request_id,
                library_stamp,
                result,
            } => {
                if library_stamp != current_stamp
                    || request_id != self.cloud_sync.conflict_body.request_id
                {
                    return;
                }
                let Some(conflict_id) = self.cloud_sync.conflict_body.loading_id.take() else {
                    return;
                };
                match result {
                    Ok(text) => {
                        self.cloud_sync.conflict_body.loaded_id = Some(conflict_id);
                        self.cloud_sync.conflict_body.text = Some(text);
                        self.cloud_sync.conflict_body.error = None;
                    }
                    Err(error) => {
                        self.cloud_sync.conflict_body.loaded_id = None;
                        self.cloud_sync.conflict_body.text = None;
                        self.cloud_sync.conflict_body.error =
                            Some(sanitize_error_message(&error));
                    }
                }
            }
            Msg::CloudSyncResolveTitleDone {
                request_id,
                library_stamp,
                item_id,
                result,
            } => {
                if library_stamp != current_stamp
                    || request_id != self.cloud_sync.resolve_request_id
                {
                    return;
                }
                self.cloud_sync.resolve_pending = None;
                match result {
                    Ok(_) => {
                        self.show_notice(
                            crate::i18n::t("已采用所选标题原稿，将在下次同步上传").to_string(),
                        );
                        self.request_query(false);
                        self.refresh_stats();
                        self.cloud_sync_refresh_selected_item();
                        if self
                            .clip_reader
                            .as_ref()
                            .is_some_and(|clip| clip.id == item_id)
                        {
                            self.bg.send(Job::ArticleFull(item_id));
                        }
                        self.cloud_sync_request_status(cx);
                        self.cloud_sync_request_conflicts(cx);
                    }
                    Err(error) => {
                        self.show_notice(sanitize_error_message(&error));
                    }
                }
            }
            _ => return,
        }
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn cloud_sync_handle_run_done(
        &mut self,
        library_stamp: String,
        library_id: Option<String>,
        action: CloudSyncAction,
        auto: bool,
        retry: Option<crate::state::cloud_sync::CloudSyncRetryInfo>,
        auth_failed: bool,
        error_kind: Option<CloudSyncErrorKind>,
        retry_after_ms: Option<u64>,
        result: std::result::Result<fullfold_core::CloudSyncSummary, String>,
        cx: &mut Context<Self>,
    ) {
        self.cloud_sync.run.pending = false;
        self.cloud_sync.run.auto = auto;
        self.cloud_sync.run.action = Some(action);
        self.cloud_sync.run.progress = None;
        self.cloud_sync.run.clock_scheduled = false;
        self.cloud_sync.run.retry = retry.clone();
        self.cloud_sync.reconnect_confirm_secure = false;
        let run_target = self.cloud_sync.run_target.take();
        let was_connected = self.cloud_sync.is_connected();
        let had_profile = self.cloud_sync.profile.is_some();
        let reconnecting = self.cloud_sync.reconnecting;
        self.cloud_sync.reconnecting = false;
        self.cloud_sync_adopt_library_identity(library_id.as_deref().or_else(|| match &result {
            Ok(summary) => summary.status.library_id.as_deref(),
            Err(_) => None,
        }));
        match result {
            Ok(summary) => self.cloud_sync_handle_run_success(
                library_stamp,
                action,
                auto,
                reconnecting,
                was_connected,
                had_profile,
                run_target,
                summary,
                cx,
            ),
            Err(error) => self.cloud_sync_handle_run_failure(
                library_stamp,
                action,
                auto,
                auth_failed,
                error_kind,
                retry_after_ms,
                reconnecting,
                was_connected,
                had_profile,
                run_target,
                error,
                cx,
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn cloud_sync_handle_run_success(
        &mut self,
        library_stamp: String,
        action: CloudSyncAction,
        auto: bool,
        reconnecting: bool,
        was_connected: bool,
        _had_profile: bool,
        run_target: Option<CloudSyncTarget>,
        summary: fullfold_core::CloudSyncSummary,
        cx: &mut Context<Self>,
    ) {
        let now = cloud_sync_now_ms();
        self.cloud_sync.run.error = None;
        self.cloud_sync.run.remaining_batches = summary.remaining_batches;
        self.cloud_sync.run.remaining_recovery = summary.remaining_recovery;
        self.cloud_sync.run.last_summary = Some(summary.clone());
        let old_profile = self.cloud_sync.profile.clone();
        let explicit_reauth = reconnecting
            || (matches!(action, CloudSyncAction::Create | CloudSyncAction::Join)
                && !was_connected);
        let mut connected_target = None;
        if let Some(target) = run_target {
            connected_target = Some(target.clone());
            if explicit_reauth {
                self.cloud_sync.mark_connected_after_reauth(target.clone());
            } else {
                // 普通手动/重试同步成功不得借 mark_connected 清掉 SecureStoreFailed。
                self.cloud_sync.mark_connected(target.clone());
            }
            if let Some(info) = self.lib.clone().filter(|_| !self.is_fake) {
                self.cloud_sync.ensure_profile_key(library_pref_key(&info));
            }
            if reconnecting
                && old_profile
                    .as_ref()
                    .is_some_and(|profile| profile.secure_store)
            {
                self.cloud_sync_finish_reconnect_secure_update(&old_profile, &target, cx);
            }
        }
        self.cloud_sync.status = summary.status.clone();
        self.cloud_sync.status_loaded = true;
        if let (Some(info), Some(profile)) = (
            self.lib.clone().filter(|_| !self.is_fake),
            self.cloud_sync.profile.as_mut(),
        ) {
            profile.record_success(&summary, now);
            if let Some(result) = self.cloud_sync.merge_result.clone() {
                profile.last_merge = Some(CloudSyncMergeOutcome::from_result(&result));
            }
            save_prefs_for(&info, Some(profile));
        }
        let fresh_connection =
            matches!(action, CloudSyncAction::Create | CloudSyncAction::Join)
                && !was_connected
                && !auto
                && connected_target.is_some();
        if fresh_connection {
            self.cloud_sync.merge_result = None;
            self.cloud_sync_enter_sync_choice(cx);
        } else {
            self.cloud_sync.awaiting_sync_choice = false;
            self.cloud_sync.reconnect_mode = false;
            self.cloud_sync.page = CloudSyncPage::Connected;
            // 重连发起的 SyncNow 已执行本次同步；这里只启用会话/定时器，不再重复触发。
            self.cloud_sync_push_session(false, cx);
        }
        if !was_connected
            && self.cloud_sync.is_connected()
            && self.window_controls.settings_tab == Some(SettingsTab::CloudSync)
            && !self.cloud_sync.conflicts_loaded
            && !self.cloud_sync.conflicts_pending
        {
            self.cloud_sync_request_conflicts(cx);
        }
        if !auto && !fresh_connection {
            let blocked = summary.status.blocked_changes.max(summary.blocked_changes);
            if blocked > 0 {
                self.show_notice(
                    crate::i18n::tf(
                        "有 {} 条超限未上传，已保留在本机",
                        &[("0", format!("{blocked}"))],
                    )
                    .to_string(),
                );
            } else if summary.remaining_batches > 0 || summary.remaining_recovery > 0 {
                self.show_notice(
                    crate::i18n::tf(
                        "分批收取已暂停：还有 {} 批云端变更、{} 项清空恢复待继续",
                        &[
                            ("0", format!("{}", summary.remaining_batches)),
                            ("1", format!("{}", summary.remaining_recovery)),
                        ],
                    )
                    .to_string(),
                );
            } else {
                self.show_notice(crate::i18n::t("云同步完成").to_string());
            }
        }
        if summary.conflicts > 0 {
            self.show_notice(crate::i18n::t("同步发现冲突，已保留双方原稿").to_string());
        }
        if summary.items_created + summary.items_updated + summary.pulled_changes > 0
            || summary.conflicts > 0
        {
            self.request_query(false);
            self.refresh_stats();
            self.cloud_sync_refresh_selected_item();
            if let Some(clip) = &self.clip_reader {
                self.bg.send(Job::ArticleFull(clip.id.clone()));
            }
        }
        self.cloud_sync_request_status(cx);
        self.cloud_sync_request_pending(cx);
        if summary.conflicts > 0
            || (self.window_controls.settings_tab == Some(SettingsTab::CloudSync)
                && !self.cloud_sync.conflicts_loaded
                && !self.cloud_sync.conflicts_pending)
        {
            self.cloud_sync_request_conflicts(cx);
        }
        let _ = library_stamp;
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn cloud_sync_handle_run_failure(
        &mut self,
        library_stamp: String,
        action: CloudSyncAction,
        auto: bool,
        auth_failed: bool,
        error_kind: Option<CloudSyncErrorKind>,
        retry_after_ms: Option<u64>,
        reconnecting: bool,
        was_connected: bool,
        had_profile: bool,
        run_target: Option<CloudSyncTarget>,
        error: String,
        cx: &mut Context<Self>,
    ) {
        let now = cloud_sync_now_ms();
        let mut category = fallback_category(error_kind, &error);
        if action == CloudSyncAction::Create
            && !matches!(
                category,
                CloudSyncErrorCategory::NeedsAuth
                    | CloudSyncErrorCategory::SpaceFull
                    | CloudSyncErrorCategory::RateLimited
                    | CloudSyncErrorCategory::PermissionDenied
            )
        {
            category = CloudSyncErrorCategory::CreateInterrupted;
        }
        let retry_until = if category == CloudSyncErrorCategory::RateLimited {
            retry_after_ms.map(|ms| now + ms as i64)
        } else {
            None
        };
        let sanitize_target = run_target
            .as_ref()
            .or(self.cloud_sync.active_target.as_ref())
            .or(self.cloud_sync.inspected_target.as_ref());
        let sanitized_error = cloud_sync_sanitize_error(&error, sanitize_target);
        // 先按未清洗的固定安全限制原文精确识别，再做脱敏，避免用户名/密钥恰与文案子串重合时丢失引导。
        let join_guidance = (action == CloudSyncAction::Join)
            .then(|| join_nonempty_library_guidance(&error))
            .flatten();
        let mapped_error = join_guidance
            .map(crate::i18n::t)
            .map(str::to_string)
            .unwrap_or_else(|| sanitized_error.clone());
        self.cloud_sync_record_failure_for_target(
            category,
            &mapped_error,
            now,
            retry_until,
            run_target.as_ref(),
            !reconnecting,
        );
        let auth_paused = auth_failed
            || category == CloudSyncErrorCategory::NeedsAuth
            || category == CloudSyncErrorCategory::RestartNeedsCreds;
        if auth_paused {
            // 暂停本次连接：保留 profile 与 auto_sync/secure_store 意愿，等待用户重新填写。
            self.cloud_sync.pause_for_auth_failure();
            self.bg.send(Job::CloudSync(CloudJob::Disconnect {
                library_stamp,
            }));
        }
        let message = if auth_paused && (was_connected || had_profile || !auto) {
            let auto_on = self
                .cloud_sync
                .profile
                .as_ref()
                .is_some_and(|profile| profile.auto_sync);
            let status = if auto_on {
                crate::i18n::t("授权失效，自动同步已暂停。")
            } else {
                crate::i18n::t("授权失效。")
            };
            format!(
                "{status}{}",
                crate::i18n::t(
                    "请重新填写凭据或重新授权；重新连接成功后会恢复自动同步并触发一次同步。"
                )
            )
        } else {
            mapped_error
        };
        self.cloud_sync.run.error = Some(message.clone());
        let fresh_attempt = matches!(action, CloudSyncAction::Create | CloudSyncAction::Join)
            && !was_connected;
        if action == CloudSyncAction::Create && fresh_attempt {
            let create_context_ok = self.cloud_sync.inspected_target.is_some()
                && self
                    .cloud_sync
                    .inspection
                    .as_ref()
                    .is_some_and(|inspection| directory_allows_create(inspection.directory));
            self.cloud_sync.confirm_create =
                category == CloudSyncErrorCategory::CreateInterrupted && create_context_ok;
            self.cloud_sync.confirm_join = false;
            self.cloud_sync.inspect_error = Some(message.clone());
            self.cloud_sync.page = CloudSyncPage::ChooseLibrary;
        } else if action == CloudSyncAction::Join && fresh_attempt {
            let join_context_ok = self.cloud_sync.inspected_target.is_some()
                && self
                    .cloud_sync
                    .inspection
                    .as_ref()
                    .is_some_and(|inspection| directory_allows_join(inspection.directory));
            self.cloud_sync.confirm_join = false;
            self.cloud_sync.inspect_error = Some(message.clone());
            if join_guidance.is_some() {
                let page = join_nonempty_library_page(join_context_ok);
                if page == CloudSyncPage::LocalChoice {
                    self.cloud_sync.merge_error = Some(message.clone());
                    self.cloud_sync_request_local_summary(cx);
                }
                self.cloud_sync.page = page;
            } else {
                self.cloud_sync.page = if join_context_ok {
                    CloudSyncPage::ChooseLibrary
                } else {
                    CloudSyncPage::Form
                };
            }
        } else if reconnecting && !auto {
            self.cloud_sync.page = CloudSyncPage::Form;
        } else {
            self.cloud_sync.page = CloudSyncPage::Connected;
        }
        self.cloud_sync_request_status(cx);
        self.cloud_sync_request_pending(cx);
        if !auto {
            self.show_notice(crate::i18n::t("云同步未完成").to_string());
        }
        cx.notify();
    }
}
