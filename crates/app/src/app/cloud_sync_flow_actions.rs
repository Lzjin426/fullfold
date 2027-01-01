//! 设置 → 云同步：检查、待上传清单与连接/图库选择表单流程。

use fullfold_core::{CloudSyncAction, CloudSyncDirectoryState, CloudSyncProvider};

use crate::state::cloud_sync::{
    CloudInspectPurpose, CloudSyncPage, apply_form_provider_preset, directory_allows_create,
    directory_allows_join,
};
use crate::*;

impl AppView {
    pub(crate) fn cloud_sync_request_pending(&mut self, cx: &mut Context<Self>) {
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        if self.is_fake || self.cloud_sync.pending_list_pending {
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

    /// 表单字段变化：作废在途/已完成测试与目录检查结果，并清掉确认标志。
    pub(crate) fn cloud_sync_invalidate_form_checks(&mut self) {
        self.cloud_sync_cancel_list_pending();
        self.cloud_sync.invalidate_form_checks();
    }

    /// 服务商示例只预填地址/端点和区域，绝不覆盖目录/前缀、凭据或触发测试。
    pub(crate) fn cloud_sync_apply_provider_preset(
        &mut self,
        endpoint: &str,
        region: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous_endpoint = self.cloud_sync.endpoint.trim().to_string();
        apply_form_provider_preset(
            &mut self.cloud_sync.endpoint,
            &mut self.cloud_sync.region,
            endpoint,
            region,
        );
        if self.cloud_sync.endpoint.trim() != previous_endpoint {
            // 换到示例地址时不携带旧地址的凭据。
            self.cloud_sync.username.clear();
            self.cloud_sync.secret.clear();
            self.cloud_sync.session_token.clear();
            self.cloud_sync.show_secret = false;
        }
        self.cloud_sync_invalidate_form_checks();
        self.sync_cloud_sync_inputs(window, cx);
        cx.notify();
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
        self.cloud_sync.region.clear();
        self.cloud_sync.prefix.clear();
        self.cloud_sync.username.clear();
        self.cloud_sync.secret.clear();
        self.cloud_sync.session_token.clear();
        self.cloud_sync.presets_open = false;
        self.cloud_sync.advanced_open = false;
        self.cloud_sync.manual_location = false;
        self.cloud_sync.manual_exact_root = false;
        self.cloud_sync.libraries = None;
        self.cloud_sync.library_list_pending = false;
        self.cloud_sync.library_list_request_id = self.cloud_sync.library_list_request_id.wrapping_add(1);
        self.cloud_sync.library_list_error = None;
        self.cloud_sync.selected_library = None;
        self.cloud_sync.inspect_purpose = CloudInspectPurpose::Manual;
        self.cloud_sync.create_base_location.clear();
        self.cloud_sync.create_attempt = 0;
        self.cloud_sync.generated_create_location = None;
        self.cloud_sync.page = CloudSyncPage::Form;
        self.cloud_sync.reconnect_mode = false;
        self.cloud_sync.reconnecting = false;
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
        if let Some(dest_root) = self.cloud_sync.merge_dest_root.take() {
            self.bg.send(Job::CloudSync(CloudJob::MergeDiscard { dest_root }));
        }
        self.cloud_sync.merge_dest_name.clear();
        self.cloud_sync.merge_target = None;
        self.cloud_sync.merge_preview = None;
        self.cloud_sync.merge_progress = None;
        self.cloud_sync.presets_open = false;
        self.cloud_sync.advanced_open = false;
        self.cloud_sync.manual_location = false;
        self.cloud_sync.manual_exact_root = false;
        self.cloud_sync.libraries = None;
        self.cloud_sync.library_list_error = None;
        self.cloud_sync.selected_library = None;
        self.cloud_sync.inspect_purpose = CloudInspectPurpose::Manual;
        self.cloud_sync.create_base_location.clear();
        self.cloud_sync.create_attempt = 0;
        self.cloud_sync.generated_create_location = None;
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
            self.cloud_sync_push_session(false, cx);
            self.sync_cloud_sync_inputs(window, cx);
            cx.notify();
            return;
        }
        self.cloud_sync_back_to_home(window, cx);
    }

    /// 首次连接一次点击完成两项只读检查；重连沿用原有凭据确认流程。
    pub(crate) fn cloud_sync_primary_form_action(&mut self, cx: &mut Context<Self>) {
        if self.cloud_sync.test.pending
            || self.cloud_sync.run.pending
            || self.cloud_sync.inspect_pending
        {
            return;
        }
        if self.cloud_sync.reconnect_mode {
            match self.cloud_sync.test.result.clone() {
                Some(Ok(())) => self.cloud_sync_begin_reconnect_submit(cx),
                _ => self.cloud_sync_test_connection(false, cx),
            }
            return;
        }
        match self.cloud_sync.test.result.clone() {
            Some(Ok(())) => {
                if self.cloud_sync.manual_location {
                    self.cloud_sync_begin_inspect(cx);
                } else {
                    self.cloud_sync_begin_list(cx);
                }
            }
            _ => self.cloud_sync_test_connection(true, cx),
        }
    }

    fn cloud_sync_start_inspect(
        &mut self,
        target: fullfold_core::CloudSyncTarget,
        purpose: CloudInspectPurpose,
        cx: &mut Context<Self>,
    ) {
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        self.cloud_sync.inspect_pending = true;
        self.cloud_sync.inspect_request_id = self.cloud_sync.inspect_request_id.wrapping_add(1);
        let request_id = self.cloud_sync.inspect_request_id;
        self.cloud_sync.inspection = None;
        self.cloud_sync.inspect_error = None;
        self.cloud_sync.confirm_create = false;
        self.cloud_sync.confirm_join = false;
        self.cloud_sync.inspected_target = Some(target.clone());
        self.cloud_sync.inspect_purpose = purpose;
        self.bg.send(Job::CloudSync(CloudJob::Inspect {
            request_id,
            library_stamp: stamp,
            target,
        }));
        cx.notify();
    }

    pub(crate) fn cloud_sync_begin_inspect(&mut self, cx: &mut Context<Self>) {
        if self.is_fake
            || self.cloud_sync.inspect_pending
            || self.cloud_sync.run.pending
            || self.cloud_sync.test.pending
        {
            return;
        }
        if self.cloud_sync.test.result != Some(Ok(())) {
            self.cloud_sync.inspect_error =
                Some(crate::i18n::t("请先完成只读连接测试").to_string());
            self.cloud_sync.page = CloudSyncPage::Form;
            cx.notify();
            return;
        }
        let target = match self.cloud_sync.build_target() {
            Ok(target) => target,
            Err(key) => {
                self.cloud_sync.inspect_error = Some(crate::i18n::t(&key).to_string());
                self.cloud_sync.page = CloudSyncPage::Form;
                cx.notify();
                return;
            }
        };
        self.cloud_sync.selected_library = None;
        self.cloud_sync.generated_create_location = None;
        self.cloud_sync.create_base_location.clear();
        self.cloud_sync.create_attempt = 0;
        self.cloud_sync_start_inspect(target, CloudInspectPurpose::Manual, cx);
    }

    pub(crate) fn cloud_sync_choose_back(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.cloud_sync.libraries.is_some()
            && !self.cloud_sync.manual_location
            && self.cloud_sync.page == CloudSyncPage::ChooseLibrary
        {
            self.cloud_sync.inspect_pending = false;
            self.cloud_sync.inspect_request_id =
                self.cloud_sync.inspect_request_id.wrapping_add(1);
            self.cloud_sync.inspection = None;
            self.cloud_sync.inspected_target = None;
            self.cloud_sync.selected_library = None;
            self.cloud_sync.generated_create_location = None;
            self.cloud_sync.inspect_error = None;
            self.cloud_sync.confirm_create = false;
            self.cloud_sync.confirm_join = false;
            self.cloud_sync.inspect_purpose = CloudInspectPurpose::Manual;
            self.cloud_sync.page = CloudSyncPage::PickLibrary;
            cx.notify();
            return;
        }
        self.cloud_sync_invalidate_form_checks();
        self.cloud_sync.page = CloudSyncPage::Form;
        self.cloud_sync.run.error = None;
        self.sync_cloud_sync_inputs(window, cx);
        cx.notify();
    }

    fn inspected_target_or_build(&self) -> Option<fullfold_core::CloudSyncTarget> {
        match self.cloud_sync.inspect_purpose {
            CloudInspectPurpose::PickExisting | CloudInspectPurpose::CreateGenerated => {
                self.cloud_sync_verified_target()
            }
            CloudInspectPurpose::Manual => self
                .cloud_sync_verified_target()
                .or_else(|| self.cloud_sync.inspected_target.clone())
                .or_else(|| self.cloud_sync.build_target().ok()),
        }
    }

    pub(crate) fn cloud_sync_choose_join(&mut self, cx: &mut Context<Self>) {
        let Some(inspection) = self.cloud_sync.inspection.clone() else {
            self.cloud_sync.inspect_error =
                Some(crate::i18n::t("请先检查云端目录").to_string());
            self.cloud_sync.page = CloudSyncPage::Form;
            cx.notify();
            return;
        };
        if self.cloud_sync.inspected_target.is_none() {
            self.cloud_sync.inspect_error =
                Some(crate::i18n::t("连接信息已变化，请返回重新检查云端目录").to_string());
            cx.notify();
            return;
        }
        if self.cloud_sync.inspect_purpose == CloudInspectPurpose::PickExisting
            && self.cloud_sync_verified_target().is_none()
        {
            self.cloud_sync.confirm_join = false;
            self.cloud_sync.confirm_create = false;
            self.cloud_sync.inspection = None;
            self.cloud_sync.inspected_target = None;
            self.cloud_sync.selected_library = None;
            self.cloud_sync.inspect_error =
                Some(crate::i18n::t("云端图库已变化，请返回重新选择").to_string());
            self.cloud_sync.page = CloudSyncPage::PickLibrary;
            cx.notify();
            return;
        }
        if !directory_allows_join(inspection.directory)
            || inspection
                .library_id
                .as_deref()
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .is_none()
        {
            self.cloud_sync.confirm_join = false;
            self.cloud_sync.confirm_create = false;
            self.cloud_sync.inspect_error = Some(match inspection.directory {
                CloudSyncDirectoryState::LibraryExists => {
                    crate::i18n::t("云端图库信息不完整，请返回检查目录或账号").to_string()
                }
                CloudSyncDirectoryState::Occupied => {
                    crate::i18n::t("当前目录已有文件占用，无法加入云端图库，请返回修改目录").to_string()
                }
                _ => crate::i18n::t("未找到云端图库，第一台请创建或检查目录/账号").to_string(),
            });
            self.cloud_sync.run.error = None;
            cx.notify();
            return;
        }
        self.cloud_sync.run.error = None;
        self.cloud_sync.inspect_error = None;
        self.cloud_sync.confirm_create = false;
        let summary = self.cloud_sync.local_summary.clone().unwrap_or_default();
        if crate::state::cloud_sync::local_summary_is_empty(&summary) {
            self.cloud_sync.confirm_join = true;
            self.cloud_sync.merge_error = None;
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
            self.cloud_sync.inspect_error =
                Some(crate::i18n::t("请先检查云端目录").to_string());
            self.cloud_sync.confirm_create = false;
            cx.notify();
            return;
        };
        if self.cloud_sync.inspected_target.is_none() {
            self.cloud_sync.confirm_create = false;
            self.cloud_sync.inspect_error =
                Some(crate::i18n::t("连接信息已变化，请返回重新检查云端目录").to_string());
            cx.notify();
            return;
        }
        self.cloud_sync.confirm_join = false;
        if directory_allows_create(inspection.directory) {
            self.cloud_sync.inspect_error = None;
            self.cloud_sync.confirm_create = true;
        } else {
            self.cloud_sync.confirm_create = false;
            self.cloud_sync.inspect_error = Some(match inspection.directory {
                CloudSyncDirectoryState::LibraryExists => crate::i18n::t(
                    "当前目录已有云端图库（即使 0 条也是既有云库），不能覆盖新建；请返回上一步更换同步目录/前缀。",
                ),
                CloudSyncDirectoryState::Occupied => crate::i18n::t(
                    "目录或对象前缀已有文件占用，请更换独立目录",
                ),
                _ => crate::i18n::t("当前目录不可新建，请返回修改目录"),
            }
            .to_string());
        }
        cx.notify();
    }

    pub(crate) fn cloud_sync_cancel_create_confirm(&mut self, cx: &mut Context<Self>) {
        self.cloud_sync.confirm_create = false;
        cx.notify();
    }

    pub(crate) fn cloud_sync_confirm_create_run(&mut self, cx: &mut Context<Self>) {
        if self.cloud_sync.run.pending
            || self.cloud_sync.test.pending
            || self.cloud_sync.inspect_pending
        {
            return;
        }
        if !self.cloud_sync.confirm_create {
            return;
        }
        let (target, inspection) = if self.cloud_sync.inspect_purpose
            == CloudInspectPurpose::CreateGenerated
        {
            let Some(target) = self.cloud_sync_verified_target() else {
                self.cloud_sync.confirm_create = false;
                self.cloud_sync.inspect_error =
                    Some(crate::i18n::t("连接信息或新位置已变化，请返回重新选择").to_string());
                self.cloud_sync.inspection = None;
                self.cloud_sync.inspected_target = None;
                self.cloud_sync.generated_create_location = None;
                self.cloud_sync.page = CloudSyncPage::PickLibrary;
                cx.notify();
                return;
            };
            let Some(inspection) = self.cloud_sync.inspection.clone() else {
                self.cloud_sync.confirm_create = false;
                self.cloud_sync.page = CloudSyncPage::PickLibrary;
                cx.notify();
                return;
            };
            (target, inspection)
        } else {
            let target = match self.cloud_sync.build_target() {
                Ok(target) => target,
                Err(key) => {
                    self.cloud_sync.confirm_create = false;
                    self.cloud_sync.run.error = Some(crate::i18n::t(&key).to_string());
                    self.cloud_sync.inspect_error = self.cloud_sync.run.error.clone();
                    self.cloud_sync.page = CloudSyncPage::Form;
                    cx.notify();
                    return;
                }
            };
            let Some(inspection) = self.cloud_sync.inspection.clone() else {
                self.cloud_sync.confirm_create = false;
                self.cloud_sync.inspect_error =
                    Some(crate::i18n::t("请先检查云端目录").to_string());
                self.cloud_sync.page = CloudSyncPage::ChooseLibrary;
                cx.notify();
                return;
            };
            let target_matches = self.cloud_sync.inspected_target.as_ref() == Some(&target);
            if !target_matches {
                self.cloud_sync.confirm_create = false;
                self.cloud_sync.inspect_error =
                    Some(crate::i18n::t("连接信息已变化，请返回修改目录后重新检查").to_string());
                self.cloud_sync.page = CloudSyncPage::Form;
                cx.notify();
                return;
            }
            (target, inspection)
        };
        if !directory_allows_create(inspection.directory) {
            self.cloud_sync.confirm_create = false;
            self.cloud_sync.inspect_error = Some(
                crate::i18n::t("当前目录已有云端图库或文件占用，请返回修改目录").to_string(),
            );
            self.cloud_sync.page = CloudSyncPage::ChooseLibrary;
            cx.notify();
            return;
        }
        self.cloud_sync.confirm_create = false;
        self.cloud_sync.run.error = None;
        self.cloud_sync.inspect_error = None;
        self.cloud_sync_start_run(CloudSyncAction::Create, Some(target), cx);
    }

    pub(crate) fn cloud_sync_cancel_join_confirm(&mut self, cx: &mut Context<Self>) {
        self.cloud_sync.confirm_join = false;
        self.cloud_sync.page = CloudSyncPage::ChooseLibrary;
        cx.notify();
    }

    pub(crate) fn cloud_sync_confirm_join_run(&mut self, cx: &mut Context<Self>) {
        if self.cloud_sync.run.pending
            || self.cloud_sync.test.pending
            || self.cloud_sync.inspect_pending
        {
            return;
        }
        if !self.cloud_sync.confirm_join {
            return;
        }
        let (target, inspection) = if self.cloud_sync.inspect_purpose
            == CloudInspectPurpose::PickExisting
        {
            let Some(target) = self.cloud_sync_verified_target() else {
                self.cloud_sync.confirm_join = false;
                self.cloud_sync.inspect_error =
                    Some(crate::i18n::t("云端图库已变化，请返回重新选择").to_string());
                self.cloud_sync.inspection = None;
                self.cloud_sync.inspected_target = None;
                self.cloud_sync.selected_library = None;
                self.cloud_sync.page = CloudSyncPage::PickLibrary;
                cx.notify();
                return;
            };
            let Some(inspection) = self.cloud_sync.inspection.clone() else {
                self.cloud_sync.confirm_join = false;
                self.cloud_sync.page = CloudSyncPage::PickLibrary;
                cx.notify();
                return;
            };
            (target, inspection)
        } else {
            let target = match self.cloud_sync.build_target() {
                Ok(target) => target,
                Err(key) => {
                    self.cloud_sync.confirm_join = false;
                    self.cloud_sync.run.error = Some(crate::i18n::t(&key).to_string());
                    self.cloud_sync.inspect_error = self.cloud_sync.run.error.clone();
                    self.cloud_sync.page = CloudSyncPage::Form;
                    cx.notify();
                    return;
                }
            };
            let Some(inspection) = self.cloud_sync.inspection.clone() else {
                self.cloud_sync.confirm_join = false;
                self.cloud_sync.inspect_error =
                    Some(crate::i18n::t("请先检查云端目录").to_string());
                self.cloud_sync.page = CloudSyncPage::ChooseLibrary;
                cx.notify();
                return;
            };
            let valid_library = inspection
                .library_id
                .as_deref()
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .is_some();
            if self.cloud_sync.inspected_target.as_ref() != Some(&target)
                || !directory_allows_join(inspection.directory)
                || !valid_library
            {
                self.cloud_sync.confirm_join = false;
                self.cloud_sync.inspect_error = Some(
                    crate::i18n::t("未确认到有效云端图库或连接信息已变化，请返回重新检查；不会创建目录").to_string(),
                );
                self.cloud_sync.page = CloudSyncPage::ChooseLibrary;
                cx.notify();
                return;
            }
            (target, inspection)
        };
        let valid_library = inspection
            .library_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .is_some();
        if !directory_allows_join(inspection.directory) || !valid_library {
            self.cloud_sync.confirm_join = false;
            self.cloud_sync.inspect_error = Some(
                crate::i18n::t("未确认到有效云端图库或连接信息已变化，请返回重新检查；不会创建目录").to_string(),
            );
            self.cloud_sync.page = CloudSyncPage::ChooseLibrary;
            cx.notify();
            return;
        }
        let summary = self.cloud_sync.local_summary.clone().unwrap_or_default();
        if !crate::state::cloud_sync::local_summary_is_empty(&summary) {
            self.cloud_sync.confirm_join = false;
            self.cloud_sync.inspect_error = Some(crate::i18n::t(
                "当前图库已有内容，不能直接加入覆盖；请选择保留原库的合并或新建空位置下载",
            )
            .to_string());
            self.cloud_sync.page = CloudSyncPage::LocalChoice;
            cx.notify();
            return;
        }
        self.cloud_sync.confirm_join = false;
        self.cloud_sync.run.error = None;
        self.cloud_sync.inspect_error = None;
        let expected_library_id = inspection
            .library_id
            .clone()
            .filter(|id| !id.trim().is_empty());
        self.cloud_sync_start_run_expected(
            CloudSyncAction::Join,
            Some(target),
            expected_library_id,
            cx,
        );
    }

    pub(crate) fn cloud_sync_choose_no_merge(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(inspection) = self.cloud_sync.inspection.clone() else {
            return;
        };
        if !directory_allows_join(inspection.directory) {
            self.cloud_sync.merge_error =
                Some(crate::i18n::t("未找到云端图库，请返回检查目录或先创建云端图库").to_string());
            cx.notify();
            return;
        }
        let Some(target) = self.inspected_target_or_build() else {
            return;
        };
        let expected_library_id = inspection
            .library_id
            .clone()
            .filter(|id| !id.trim().is_empty());
        self.pending_cloud_join = Some(target);
        self.pending_cloud_join_root = None;
        self.pending_cloud_join_expected = expected_library_id;
        self.open_cloud_download_welcome(cx);
        let _ = window;
        cx.notify();
    }
}

#[path = "cloud_sync_flow_merge.rs"]
mod merge;
#[path = "cloud_sync_flow_connection.rs"]
mod connection;
#[path = "cloud_sync_flow_picker.rs"]
mod picker;
