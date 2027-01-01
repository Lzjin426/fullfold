//! 云同步消息：图库发现列表与选库/新建检查结果的落点（从消息主文件拆出）。

use super::*;
use crate::state::cloud_sync::{CloudInspectPurpose, CloudSyncPage, sanitize_error_message};
use crate::*;
use fullfold_core::CloudSyncDirectoryState;

impl AppView {
    pub(super) fn cloud_sync_handle_inspect_done(
        &mut self,
        request_id: u64,
        library_stamp: String,
        result: std::result::Result<
            (
                fullfold_core::CloudSyncTargetInspection,
                fullfold_core::CloudSyncLocalSummary,
            ),
            String,
        >,
        current_stamp: &str,
        cx: &mut Context<Self>,
    ) {
        if library_stamp != current_stamp || request_id != self.cloud_sync.inspect_request_id {
            return;
        }
        self.cloud_sync.inspect_pending = false;
        let purpose = self.cloud_sync.inspect_purpose;
        match result {
            Ok((inspection, local)) => {
                self.cloud_sync.local_summary = Some(local);
                match purpose {
                    CloudInspectPurpose::Manual => {
                        self.cloud_sync.inspection = Some(inspection);
                        self.cloud_sync.inspect_error = None;
                        self.cloud_sync.confirm_create = false;
                        self.cloud_sync.confirm_join = false;
                        self.cloud_sync.page = CloudSyncPage::ChooseLibrary;
                    }
                    CloudInspectPurpose::PickExisting => {
                        let selected = self.cloud_sync.selected_library.clone();
                        let location_ok = selected.as_ref().is_some_and(|entry| {
                            self.cloud_sync
                                .inspected_target
                                .as_ref()
                                .is_some_and(|target| target.prefix == entry.location)
                        });
                        let identity_ok = selected.as_ref().is_some_and(|entry| {
                            inspection.directory == CloudSyncDirectoryState::LibraryExists
                                && inspection.library_id.as_deref()
                                    == Some(entry.library_id.as_str())
                        });
                        if location_ok && identity_ok {
                            self.cloud_sync.inspection = Some(inspection);
                            self.cloud_sync.inspect_error = None;
                            self.cloud_sync.confirm_create = false;
                            self.cloud_sync.confirm_join = false;
                            self.cloud_sync.page = CloudSyncPage::ChooseLibrary;
                        } else {
                            self.cloud_sync.inspection = None;
                            self.cloud_sync.inspected_target = None;
                            self.cloud_sync.selected_library = None;
                            self.cloud_sync.inspect_purpose = CloudInspectPurpose::Manual;
                            self.cloud_sync.inspect_error = Some(sanitize_error_message(
                                crate::i18n::t("云端图库已变化，请返回重新选择"),
                            ));
                            self.cloud_sync.page = CloudSyncPage::PickLibrary;
                        }
                    }
                    CloudInspectPurpose::CreateGenerated => {
                        let location_ok = self
                            .cloud_sync
                            .generated_create_location
                            .as_deref()
                            .is_some_and(|location| {
                                self.cloud_sync
                                    .inspected_target
                                    .as_ref()
                                    .is_some_and(|target| target.prefix == location)
                            });
                        if !location_ok {
                            self.cloud_sync.inspection = None;
                            self.cloud_sync.inspected_target = None;
                            self.cloud_sync.generated_create_location = None;
                            self.cloud_sync.inspect_purpose = CloudInspectPurpose::Manual;
                            self.cloud_sync.inspect_error = Some(sanitize_error_message(
                                crate::i18n::t("连接信息或新位置已变化，请返回重新选择"),
                            ));
                            self.cloud_sync.page = CloudSyncPage::PickLibrary;
                        } else if matches!(
                            inspection.directory,
                            CloudSyncDirectoryState::Missing | CloudSyncDirectoryState::Empty
                        ) {
                            self.cloud_sync.inspection = Some(inspection);
                            self.cloud_sync.inspect_error = None;
                            self.cloud_sync.confirm_create = true;
                            self.cloud_sync.confirm_join = false;
                            self.cloud_sync.page = CloudSyncPage::ChooseLibrary;
                        } else if matches!(
                            inspection.directory,
                            CloudSyncDirectoryState::LibraryExists
                                | CloudSyncDirectoryState::Occupied
                        ) {
                            self.cloud_sync_retry_create_candidate(cx);
                        } else {
                            self.cloud_sync.confirm_create = false;
                            self.cloud_sync.inspection = None;
                            self.cloud_sync.page = CloudSyncPage::PickLibrary;
                        }
                    }
                }
            }
            Err(error) => {
                let message = sanitize_error_message(&error);
                match purpose {
                    CloudInspectPurpose::Manual => {
                        self.cloud_sync.inspection = None;
                        self.cloud_sync.inspected_target = None;
                        self.cloud_sync.confirm_create = false;
                        self.cloud_sync.confirm_join = false;
                        self.cloud_sync.inspect_error = Some(message);
                        self.cloud_sync.page = CloudSyncPage::Form;
                    }
                    CloudInspectPurpose::PickExisting => {
                        self.cloud_sync.inspection = None;
                        self.cloud_sync.inspected_target = None;
                        self.cloud_sync.selected_library = None;
                        self.cloud_sync.inspect_purpose = CloudInspectPurpose::Manual;
                        self.cloud_sync.confirm_create = false;
                        self.cloud_sync.confirm_join = false;
                        self.cloud_sync.inspect_error = Some(message);
                        self.cloud_sync.page = CloudSyncPage::PickLibrary;
                    }
                    CloudInspectPurpose::CreateGenerated => {
                        self.cloud_sync.inspection = None;
                        self.cloud_sync.inspected_target = None;
                        self.cloud_sync.generated_create_location = None;
                        self.cloud_sync.inspect_purpose = CloudInspectPurpose::Manual;
                        self.cloud_sync.confirm_create = false;
                        self.cloud_sync.confirm_join = false;
                        self.cloud_sync.inspect_error = Some(message);
                        self.cloud_sync.page = CloudSyncPage::PickLibrary;
                    }
                }
            }
        }
    }

    pub(super) fn cloud_sync_handle_library_list_done(
        &mut self,
        request_id: u64,
        library_stamp: String,
        result: std::result::Result<fullfold_core::CloudSyncLibraryList, String>,
        current_stamp: &str,
        cx: &mut Context<Self>,
    ) {
        let _ = cx;
        if library_stamp != current_stamp || request_id != self.cloud_sync.library_list_request_id {
            return;
        }
        self.cloud_sync.library_list_pending = false;
        self.cloud_sync.selected_library = None;
        self.cloud_sync.inspection = None;
        self.cloud_sync.inspected_target = None;
        self.cloud_sync.confirm_create = false;
        self.cloud_sync.confirm_join = false;
        match result {
            Ok(list) => {
                self.cloud_sync.libraries = Some(list);
                self.cloud_sync.library_list_error = None;
            }
            Err(error) => {
                self.cloud_sync.libraries = None;
                self.cloud_sync.library_list_error = Some(sanitize_error_message(&error));
            }
        }
        self.cloud_sync.page = CloudSyncPage::PickLibrary;
    }
}
