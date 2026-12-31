//! 云同步状态迁移（合并库进入三选、三选后进入已连接），供动作流水线与纯状态回归共用。

use fullfold_core::{CloudSyncMergeResult, CloudSyncTarget};

use super::{CloudSyncPage, CloudSyncPrefs, CloudSyncState};

impl CloudSyncState {
    /// 合并库切换完成：停在 SyncChoice，不静默自动同步/写安全存储，保留合并结果供展示与摘要。
    pub fn enter_merge_sync_choice(
        &mut self,
        key: String,
        prefs: CloudSyncPrefs,
        target: CloudSyncTarget,
        result: CloudSyncMergeResult,
    ) {
        self.reset_for_library();
        self.profile_key = Some(key);
        self.provider = prefs.provider;
        self.endpoint = prefs.endpoint.clone();
        self.bucket = prefs.bucket.clone();
        self.region = prefs.region.clone();
        self.prefix = prefs.prefix.clone();
        self.profile = Some(prefs);
        self.active_target = Some(target);
        self.awaiting_sync_choice = true;
        self.sync_choice_is_merge = true;
        self.merge_result = Some(result);
        self.page = CloudSyncPage::SyncChoice;
    }

    /// 三选生效：消费待定合并结果，保留 `merge_result` 供结果展示，清零等待三选标记。
    pub fn enter_connected_after_mode(
        &mut self,
        prefs: CloudSyncPrefs,
        merge_result: Option<CloudSyncMergeResult>,
    ) {
        self.provider = prefs.provider;
        self.endpoint = prefs.endpoint.clone();
        self.bucket = prefs.bucket.clone();
        self.region = prefs.region.clone();
        self.prefix = prefs.prefix.clone();
        self.profile = Some(prefs);
        self.awaiting_sync_choice = false;
        self.sync_choice_is_merge = false;
        self.pending_merge_ready = None;
        self.merge_result = merge_result;
        self.merge_preview = None;
        self.merge_progress = None;
        self.merge_dest_root = None;
        self.merge_dest_name.clear();
        self.merge_target = None;
        self.confirm_action = None;
        self.confirm_disconnect = false;
        self.confirm_create = false;
        self.confirm_join = false;
        self.confirm_change_account = false;
        self.confirm_disable_secure = false;
        self.reconnect_mode = false;
        self.reconnecting = false;
        self.reconnect_confirm_secure = false;
        self.run.error = None;
        self.run.retry = None;
        self.page = CloudSyncPage::Connected;
    }

    /// 合并准备/切库失败：清理待定合并态并回到 LocalChoice，返回待丢弃的暂存根目录。
    /// 不触碰当前原库的 profile / active_target / 会话。
    pub fn fail_merge_prepare(&mut self, error: Option<String>) -> Vec<std::path::PathBuf> {
        let mut discard_roots: Vec<std::path::PathBuf> = Vec::new();
        if let Some(ready) = self.pending_merge_ready.take() {
            discard_roots.push(ready.dest_root);
        }
        if let Some(dest) = self.merge_dest_root.take() {
            if !discard_roots.contains(&dest) {
                discard_roots.push(dest);
            }
        }
        self.merge_apply_pending = false;
        self.merge_preview_pending = false;
        self.merge_progress = None;
        self.merge_error = error;
        self.merge_preview = None;
        self.merge_dest_name.clear();
        self.merge_target = None;
        self.page = CloudSyncPage::LocalChoice;
        discard_roots
    }
}
