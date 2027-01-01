//! 云同步：云端图库发现、按名称选择、按本机库名新建候选与目标复核。

use crate::state::cloud_sync::{
    CloudInspectPurpose, CloudSyncPage, cloud_new_library_location, sanitize_cloud_library_name,
    target_with_cloud_location,
};
use crate::*;

impl AppView {
    /// 普通流程：连接测试通过后只读列出服务地址/所选存储桶下一层的可用云端图库。
    pub(crate) fn cloud_sync_begin_list(&mut self, cx: &mut Context<Self>) {
        let Some(stamp) = self.cloud_sync_stamp() else {
            return;
        };
        if self.is_fake
            || self.cloud_sync.library_list_pending
            || self.cloud_sync.run.pending
            || self.cloud_sync.test.pending
            || self.cloud_sync.inspect_pending
        {
            return;
        }
        let target = match self.cloud_sync.build_target() {
            Ok(target) => target,
            Err(key) => {
                self.cloud_sync.library_list_error = Some(crate::i18n::t(&key).to_string());
                self.cloud_sync.page = CloudSyncPage::Form;
                cx.notify();
                return;
            }
        };
        self.cloud_sync.library_list_pending = true;
        self.cloud_sync.library_list_request_id =
            self.cloud_sync.library_list_request_id.wrapping_add(1);
        let request_id = self.cloud_sync.library_list_request_id;
        self.cloud_sync.library_list_error = None;
        self.cloud_sync.libraries = None;
        self.cloud_sync.selected_library = None;
        self.cloud_sync.inspection = None;
        self.cloud_sync.inspected_target = None;
        self.cloud_sync.inspect_error = None;
        self.cloud_sync.inspect_pending = false;
        self.cloud_sync.confirm_create = false;
        self.cloud_sync.confirm_join = false;
        self.cloud_sync.inspect_purpose = CloudInspectPurpose::Manual;
        self.bg.send(Job::CloudSync(CloudJob::ListLibraries {
            request_id,
            library_stamp: stamp,
            target,
            scope: String::new(),
        }));
        self.cloud_sync.page = CloudSyncPage::PickLibrary;
        cx.notify();
    }

    pub(crate) fn cloud_sync_retry_list(&mut self, cx: &mut Context<Self>) {
        if self.cloud_sync.test.result == Some(Ok(())) {
            self.cloud_sync_begin_list(cx);
        } else {
            self.cloud_sync_test_connection(true, cx);
        }
    }

    pub(crate) fn cloud_sync_cancel_list_pending(&mut self) {
        if self.cloud_sync.library_list_pending
            && let Some(stamp) = self.cloud_sync_stamp()
        {
            let request_id = self.cloud_sync.library_list_request_id;
            self.bg.send(Job::CloudSync(CloudJob::CancelLibraryList {
                library_stamp: stamp,
                request_id,
            }));
        }
    }

    /// 选库页点选一个已有云端图库：立刻按精确实际位置重新只读检查（仍走现有确认链）。
    pub(crate) fn cloud_sync_pick_library(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.is_fake
            || self.cloud_sync.run.pending
            || self.cloud_sync.inspect_pending
            || self.cloud_sync.library_list_pending
        {
            return;
        }
        let Some(entry) = self
            .cloud_sync
            .libraries
            .as_ref()
            .and_then(|list| list.libraries.get(index))
            .cloned()
        else {
            return;
        };
        let base = match self.cloud_sync.build_target() {
            Ok(target) => target,
            Err(key) => {
                self.cloud_sync.inspect_error = Some(crate::i18n::t(&key).to_string());
                cx.notify();
                return;
            }
        };
        let target = target_with_cloud_location(&base, &entry.location);
        self.cloud_sync.selected_library = Some(entry);
        self.cloud_sync.generated_create_location = None;
        self.cloud_sync.create_base_location.clear();
        self.cloud_sync.create_attempt = 0;
        self.cloud_sync.page = CloudSyncPage::ChooseLibrary;
        self.cloud_sync_start_inspect(target, CloudInspectPurpose::PickExisting, cx);
    }

    /// 选库页新建：用当前本机图库名生成安全独立位置，先只读核对是否空闲，再进入确认。
    pub(crate) fn cloud_sync_choose_new_library(&mut self, cx: &mut Context<Self>) {
        if self.is_fake
            || self.cloud_sync.run.pending
            || self.cloud_sync.inspect_pending
            || self.cloud_sync.library_list_pending
        {
            return;
        }
        let (lib_name, _) = self.cloud_local_names();
        let base = sanitize_cloud_library_name(&lib_name);
        self.cloud_sync.create_base_location = base;
        self.cloud_sync.create_attempt = 0;
        self.cloud_sync.selected_library = None;
        self.cloud_sync.inspect_error = None;
        self.cloud_sync_start_create_candidate(cx);
    }

    fn cloud_sync_start_create_candidate(&mut self, cx: &mut Context<Self>) {
        let base = if self.cloud_sync.create_base_location.is_empty() {
            let (lib_name, _) = self.cloud_local_names();
            self.cloud_sync.create_base_location = sanitize_cloud_library_name(&lib_name);
            self.cloud_sync.create_base_location.clone()
        } else {
            self.cloud_sync.create_base_location.clone()
        };
        let location = cloud_new_library_location(&base, self.cloud_sync.create_attempt);
        let base_target = match self.cloud_sync.build_target() {
            Ok(target) => target,
            Err(key) => {
                self.cloud_sync.inspect_error = Some(crate::i18n::t(&key).to_string());
                self.cloud_sync.page = CloudSyncPage::PickLibrary;
                cx.notify();
                return;
            }
        };
        let target = target_with_cloud_location(&base_target, &location);
        self.cloud_sync.generated_create_location = Some(location);
        self.cloud_sync.selected_library = None;
        self.cloud_sync.page = CloudSyncPage::ChooseLibrary;
        self.cloud_sync_start_inspect(target, CloudInspectPurpose::CreateGenerated, cx);
    }

    /// 只读核对发现生成的新位置已被既有图库/文件占用时，有限次尝试可读后缀且绝不覆盖。
    pub(crate) fn cloud_sync_retry_create_candidate(&mut self, cx: &mut Context<Self>) {
        if self.cloud_sync.create_attempt >= 20 {
            self.cloud_sync.inspect_error = Some(
                crate::i18n::t(
                    "没有找到可用的新位置，请返回选择已有图库，或展开高级手动指定其他位置",
                )
                .to_string(),
            );
            self.cloud_sync.inspection = None;
            self.cloud_sync.inspected_target = None;
            self.cloud_sync.generated_create_location = None;
            self.cloud_sync.page = CloudSyncPage::PickLibrary;
            cx.notify();
            return;
        }
        self.cloud_sync.create_attempt = self.cloud_sync.create_attempt.saturating_add(1);
        self.cloud_sync.inspect_pending = true;
        self.cloud_sync.inspection = None;
        self.cloud_sync.inspect_error = None;
        self.cloud_sync_start_create_candidate(cx);
    }

    fn cloud_sync_connection_base_matches(&self, target: &fullfold_core::CloudSyncTarget) -> bool {
        let Ok(mut base) = self.cloud_sync.build_target() else {
            return false;
        };
        base.prefix = target.prefix.clone();
        base == *target
    }

    /// 确认与调用入口统一核对：目的、精确位置、图库身份与当前表单连接信息必须一致。
    pub(crate) fn cloud_sync_verified_target(&self) -> Option<fullfold_core::CloudSyncTarget> {
        let target = self.cloud_sync.inspected_target.clone()?;
        let inspection = self.cloud_sync.inspection.as_ref()?;
        if !self.cloud_sync_connection_base_matches(&target) {
            return None;
        }
        match self.cloud_sync.inspect_purpose {
            CloudInspectPurpose::Manual => {
                (self.cloud_sync.build_target().ok()? == target).then_some(target)
            }
            CloudInspectPurpose::PickExisting => {
                let selected = self.cloud_sync.selected_library.as_ref()?;
                let location_matches = selected.location == target.prefix;
                let identity_matches = inspection.directory
                    == CloudSyncDirectoryState::LibraryExists
                    && inspection.library_id.as_deref() == Some(selected.library_id.as_str());
                (location_matches && identity_matches).then_some(target)
            }
            CloudInspectPurpose::CreateGenerated => {
                let generated = self.cloud_sync.generated_create_location.as_deref()?;
                (generated == target.prefix
                    && matches!(
                        inspection.directory,
                        CloudSyncDirectoryState::Missing | CloudSyncDirectoryState::Empty
                    ))
                .then_some(target)
            }
        }
    }

    /// 选库页返回表单修改连接：保留已填字段，停止在途列表并清空过期结果。
    pub(crate) fn cloud_sync_picker_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cloud_sync_invalidate_form_checks();
        self.cloud_sync.page = CloudSyncPage::Form;
        self.cloud_sync.run.error = None;
        self.sync_cloud_sync_inputs(window, cx);
        cx.notify();
    }
}
