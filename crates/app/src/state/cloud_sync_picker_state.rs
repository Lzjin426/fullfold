//! 云同步发现/选库状态的重置辅助（保持入口状态字段一致复位）。

use super::{CloudInspectPurpose, CloudSyncState};

impl CloudSyncState {
    /// 切库、清空连接或断开时：退出手动位置与选库，清掉列表/候选和进行中请求。
    pub(crate) fn reset_library_discovery(&mut self) {
        self.manual_location = false;
        self.manual_exact_root = false;
        self.reset_discovery_checks();
    }

    /// 表单字段或检查失效时：只清列表、已选库、候选位置与请求号，保留手动位置开关。
    pub(crate) fn reset_discovery_checks(&mut self) {
        self.libraries = None;
        self.library_list_pending = false;
        self.library_list_request_id = self.library_list_request_id.wrapping_add(1);
        self.library_list_error = None;
        self.selected_library = None;
        self.inspect_purpose = CloudInspectPurpose::Manual;
        self.create_base_location.clear();
        self.create_attempt = 0;
        self.generated_create_location = None;
    }
}
