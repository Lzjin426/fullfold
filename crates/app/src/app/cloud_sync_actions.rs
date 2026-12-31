//! 设置 → 云同步：界面动作、异步回包与回到原窗口刷新。

use crate::state::cloud_sync::{CloudSyncRunUi, library_pref_key, load_prefs_for, save_prefs_for};
use crate::ui::settings_modal::SettingsTab;
use crate::*;
use fullfold_core::{CloudSyncAction, CloudSyncProgress};

fn now_ms() -> i64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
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
        self.cloud_sync.reset_for_library();
        if let Some(info) = info {
            let key = library_pref_key(&info);
            let mut profile = load_prefs_for(&info);
            // 旧版本或未授权安全保存的 profile 不允许自动联网：自动同步必须同时获得安全保存授权。
            if let Some(current) = profile.as_mut() {
                if current.auto_sync && !current.secure_store {
                    current.auto_sync = false;
                    save_prefs_for(&info, Some(current));
                }
            }
            self.cloud_sync.apply_loaded_profile(key, profile);
        }
        self.sync_cloud_sync_inputs(window, cx);
        self.cloud_sync_request_status(cx);
        // 面板正打开时按需加载一次冲突；启动/切库本身不主动枚举冲突。
        if self.window_controls.settings_tab == Some(SettingsTab::CloudSync)
            && self.cloud_sync.profile.is_some()
            && !self.cloud_sync.conflicts_loaded
            && !self.cloud_sync.conflicts_pending
        {
            self.cloud_sync_request_conflicts(cx);
        }
        self.cloud_sync_begin_restore(cx);
    }

    pub(crate) fn cloud_sync_enter(&mut self, cx: &mut Context<Self>) {
        if self.cloud_sync_stamp().is_some() && !self.is_fake {
            self.cloud_sync_request_status(cx);
            if self.cloud_sync.profile.is_some()
                && !self.cloud_sync.conflicts_loaded
                && !self.cloud_sync.conflicts_pending
            {
                self.cloud_sync_request_conflicts(cx);
            }
        }
    }

    pub(crate) fn cloud_sync_request_status(&mut self, cx: &mut Context<Self>) {
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        if self.is_fake {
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

    pub(crate) fn cloud_sync_test_connection(&mut self, cx: &mut Context<Self>) {
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        if self.cloud_sync.test.pending || self.cloud_sync.run.pending {
            return;
        }
        let target = match self.cloud_sync.build_target() {
            Ok(target) => target,
            Err(key) => {
                self.cloud_sync.test.result = Some(Err(crate::i18n::t(key).to_string()));
                cx.notify();
                return;
            }
        };
        self.cloud_sync.test.request_id = self.cloud_sync.test.request_id.wrapping_add(1);
        let request_id = self.cloud_sync.test.request_id;
        self.cloud_sync.test.pending = true;
        self.cloud_sync.test.result = None;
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
            self.show_notice(crate::i18n::t(key).to_string());
            return;
        }
        self.cloud_sync.confirm_action = Some(action);
        self.cloud_sync.confirm_disconnect = false;
        cx.notify();
    }

    pub(crate) fn cloud_sync_cancel_confirm(&mut self, cx: &mut Context<Self>) {
        self.cloud_sync.confirm_action = None;
        self.cloud_sync.confirm_disconnect = false;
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
        let Some(target) = self.cloud_sync.active_target.clone() else {
            self.show_notice(crate::i18n::t("请先连接云端并保存本次会话凭据").to_string());
            return;
        };
        self.cloud_sync_start_run(action, Some(target), cx);
    }

    pub(crate) fn cloud_sync_start_run(
        &mut self,
        action: CloudSyncAction,
        existing_target: Option<fullfold_core::CloudSyncTarget>,
        cx: &mut Context<Self>,
    ) {
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        if self.cloud_sync.run.pending || self.cloud_sync.test.pending {
            return;
        }
        let target = match existing_target {
            Some(target) => target,
            None => match self.cloud_sync.build_target() {
                Ok(target) => target,
                Err(key) => {
                    self.cloud_sync.run.error = Some(crate::i18n::t(key).to_string());
                    cx.notify();
                    return;
                }
            },
        };
        let request_id = self.cloud_sync.run.request_id.wrapping_add(1);
        self.cloud_sync.run = CloudSyncRunUi {
            pending: true,
            request_id,
            auto: false,
            action: Some(action),
            progress: Some(CloudSyncProgress::Connecting),
            error: None,
            retry: None,
            last_summary: self.cloud_sync.run.last_summary.clone(),
            remaining_batches: 0,
            remaining_recovery: 0,
        };
        self.cloud_sync.run_target = Some(target.clone());
        self.cloud_sync.confirm_action = None;
        self.cloud_sync.confirm_disconnect = false;
        self.bg.send(Job::CloudSync(CloudJob::Run {
            request_id,
            library_stamp: stamp,
            action,
            target,
        }));
        cx.notify();
    }

    /// 加入已有云端图库后本地图库 ID 采用远端身份：同步更新窗口信息与偏好键，
    /// 避免后续请求或重启后的非敏感配置仍指向旧身份。
    fn cloud_sync_adopt_library_identity(&mut self, new_id: Option<&str>) {
        let Some(new_id) = new_id.map(str::trim).filter(|id| !id.is_empty()) else {
            return;
        };
        let Some(old_info) = self.lib.clone().filter(|_| !self.is_fake) else {
            return;
        };
        if old_info.id == new_id {
            return;
        }
        let old_key = library_pref_key(&old_info);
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
        if let Some(profile) = self.cloud_sync.profile.as_ref() {
            save_prefs_for(&new_info, Some(profile));
        }
    }

    pub(crate) fn cloud_sync_toggle_auto(&mut self, cx: &mut Context<Self>) {
        if !self.cloud_sync.is_connected() {
            return;
        }
        let next = self
            .cloud_sync
            .profile
            .as_ref()
            .map(|profile| !profile.auto_sync)
            .unwrap_or(false);
        if next {
            if !self.cloud_sync_secure_store_allowed() {
                self.show_notice(
                    crate::i18n::t("请先允许系统安全保存凭据，再开启自动同步").to_string(),
                );
                return;
            }
            if self.cloud_sync.credential_saving {
                self.show_notice(
                    crate::i18n::t("请等待系统安全保存完成后再开启自动同步").to_string(),
                );
                return;
            }
        }
        if let Some(profile) = &mut self.cloud_sync.profile {
            profile.auto_sync = next;
            if let Some(info) = self.lib.as_ref().filter(|_| !self.is_fake) {
                save_prefs_for(info, Some(profile));
            }
        }
        self.cloud_sync_push_session(next, cx);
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
        self.show_notice(
            if next {
                crate::i18n::t("已开启自动同步：运行期间每两分钟轻查云端")
            } else {
                crate::i18n::t("已关闭自动同步，不会在后台自动联网")
            }
            .to_string(),
        );
        cx.notify();
    }

    pub(crate) fn cloud_sync_push_session(&mut self, trigger: bool, cx: &mut Context<Self>) {
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        let auto_sync = self.cloud_sync.profile.as_ref().is_some_and(|profile| {
            profile.auto_sync && profile.secure_store && !self.cloud_sync.credential_saving
        });
        let target = if auto_sync {
            self.cloud_sync.active_target.clone()
        } else {
            None
        };
        self.bg.send(Job::CloudSync(CloudJob::UpdateSession {
            library_stamp: stamp,
            target,
            auto_sync: auto_sync && self.cloud_sync.active_target.is_some(),
            trigger,
        }));
        cx.notify();
    }

    pub(crate) fn cloud_sync_disconnect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        let delete_key = self.cloud_sync_disconnect_delete_key();
        if let Some(info) = self.lib.as_ref().filter(|_| !self.is_fake) {
            save_prefs_for(info, None);
        }
        self.bg.send(Job::CloudSync(CloudJob::Disconnect {
            library_stamp: stamp.clone(),
        }));
        self.cloud_sync.clear_connection();
        if let Some(key) = delete_key {
            self.cloud_sync_queue_detached_delete(key, stamp, cx);
        }
        self.sync_cloud_sync_inputs(window, cx);
        if self.window_controls.settings_tab == Some(SettingsTab::CloudSync) {
            self.grid_focus.focus(window, cx);
        }
        self.show_notice(crate::i18n::t("已断开云同步连接，本地图库与文件未删除").to_string());
        self.cloud_sync_request_status(cx);
        cx.notify();
    }

    /// 同步/合并完成后原地重读当前选中项（复用既有 Item/Items 回包更新 sel_item），
    /// 不先清空 sel_item、不改当前编辑草稿；用于让信息栏与列表/阅读器即时一致。
    fn cloud_sync_refresh_selected_item(&mut self) {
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
            _ => self
                .bg
                .send(Job::Items(self.collection.selection.clone())),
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
        self.bg.send(Job::CloudSync(CloudJob::Foreground {
            library_stamp: stamp,
        }));
        if self.window_controls.settings_tab == Some(SettingsTab::CloudSync) {
            self.cloud_sync_request_status(cx);
        }
    }

    pub(crate) fn cloud_sync_shutdown(&self) {
        self.bg.send(Job::CloudSync(CloudJob::Shutdown));
    }

    pub(crate) fn handle_cloud_sync_message(
        &mut self,
        msg: Msg,
        window: &mut Window,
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
                    self.cloud_sync.status = status;
                    self.cloud_sync.status_loaded = true;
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
                self.cloud_sync.test.pending = false;
                self.cloud_sync.test.result = Some(result);
            }
            Msg::CloudSyncProgress {
                library_stamp,
                request_id,
                auto,
                progress,
            } => {
                if library_stamp != current_stamp {
                    return;
                }
                if auto {
                    if !self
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
                    self.cloud_sync.run.pending = true;
                    self.cloud_sync.run.auto = true;
                    self.cloud_sync.run.action = Some(CloudSyncAction::SyncNow);
                    self.cloud_sync.run.progress = Some(progress);
                    self.cloud_sync.run.retry = None;
                    self.cloud_sync.run.error = None;
                } else if request_id == Some(self.cloud_sync.run.request_id)
                    && !self.cloud_sync.run.auto
                {
                    self.cloud_sync.run.pending = true;
                    self.cloud_sync.run.progress = Some(progress);
                    self.cloud_sync.run.retry = None;
                } else {
                    return;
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
                result,
            } => {
                if library_stamp != current_stamp {
                    return;
                }
                if auto {
                    if !self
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
                self.cloud_sync.run.pending = false;
                self.cloud_sync.run.auto = auto;
                self.cloud_sync.run.action = Some(action);
                self.cloud_sync.run.progress = None;
                self.cloud_sync.run.retry = retry.clone();
                let run_target = self.cloud_sync.run_target.take();
                let was_connected = self.cloud_sync.is_connected();
                self.cloud_sync_adopt_library_identity(library_id.as_deref().or_else(|| {
                    match &result {
                        Ok(summary) => summary.status.library_id.as_deref(),
                        Err(_) => None,
                    }
                }));
                match result {
                    Ok(summary) => {
                        self.cloud_sync.run.error = None;
                        self.cloud_sync.run.remaining_batches = summary.remaining_batches;
                        self.cloud_sync.run.remaining_recovery = summary.remaining_recovery;
                        self.cloud_sync.run.last_summary = Some(summary.clone());
                        if let Some(target) = run_target {
                            self.cloud_sync.mark_connected(target);
                        }
                        // 断开后在同一会话重新连接不会经过 apply_loaded_profile；补回图库偏好键，
                        // 否则系统安全存储回执/保存会因 profile_key 为空被误判为过期。
                        if let Some(info) = self.lib.clone().filter(|_| !self.is_fake) {
                            self.cloud_sync.ensure_profile_key(library_pref_key(&info));
                        }
                        self.cloud_sync.status = summary.status.clone();
                        self.cloud_sync.status_loaded = true;
                        if let (Some(info), Some(profile)) = (
                            self.lib.clone().filter(|_| !self.is_fake),
                            &mut self.cloud_sync.profile,
                        ) {
                            profile.record_success(&summary, now_ms());
                            save_prefs_for(&info, Some(profile));
                        }
                        self.cloud_sync_push_session(false, cx);
                        if !was_connected
                            && self.cloud_sync.is_connected()
                            && self.window_controls.settings_tab == Some(SettingsTab::CloudSync)
                        {
                            // 凭据表单在连接成功后收起，焦点已随输入框卸载；
                            // 归还根焦点，保证 Esc 仍能取消断开确认或退出设置。
                            self.grid_focus.focus(window, cx);
                        }
                        if !auto {
                            if summary.remaining_batches > 0 || summary.remaining_recovery > 0 {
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
                            self.show_notice(
                                crate::i18n::t("同步发现冲突，已保留双方原稿").to_string(),
                            );
                        }
                        if summary.items_created + summary.items_updated + summary.pulled_changes
                            > 0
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
                        if summary.conflicts > 0
                            || (self.window_controls.settings_tab == Some(SettingsTab::CloudSync)
                                && !self.cloud_sync.conflicts_loaded
                                && !self.cloud_sync.conflicts_pending)
                        {
                            self.cloud_sync_request_conflicts(cx);
                        }
                    }
                    Err(error) => {
                        if action == CloudSyncAction::Join && error.contains("只有空图库") {
                            // 非空图库默认分开：保留本机原库，复用既有新建资料库入口选择新空位置下载。
                            if let Some(target) = run_target {
                                self.cloud_sync.run.error = None;
                                self.pending_cloud_join = Some(target);
                                self.pending_cloud_join_root = None;
                                self.open_cloud_download_welcome(cx);
                                self.cloud_sync_request_status(cx);
                                return;
                            }
                        }
                        self.cloud_sync.run.error = Some(if auth_failed && was_connected {
                            let auto_on = self.cloud_sync.profile.as_ref().is_some_and(|p| p.auto_sync);
                            let status = if auto_on {
                                crate::i18n::t("云端拒绝了当前凭据，自动同步已暂停。")
                            } else {
                                crate::i18n::t("云端拒绝了当前凭据。")
                            };
                            let reconnect = crate::i18n::t("请选择「断开连接」，输入新凭据，再点「连接并同步」。");
                            if auto_on {
                                let resume = crate::i18n::t("连接成功后，请重新开启「系统安全保存」和「自动同步」。");
                                format!("{status} {reconnect} {resume}")
                            } else {
                                format!("{status} {reconnect}")
                            }
                        } else {
                            error
                        });
                        self.cloud_sync_request_status(cx);
                        if !auto && !self.cloud_sync.run.pending {
                            self.show_notice(crate::i18n::t("云同步未完成").to_string());
                        }
                    }
                }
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
                        self.cloud_sync.conflicts_error = Some(error);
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
                        self.cloud_sync.conflict_body.error = Some(error);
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
                        self.show_notice(error);
                    }
                }
            }
            _ => return,
        }
        cx.notify();
    }
}
