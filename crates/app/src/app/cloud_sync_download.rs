//! 设置 → 云同步：非空图库选择加入时，复用既有新建资料库入口在新位置下载远端图库。

use crate::*;
use fullfold_core::CloudSyncAction;

impl AppView {
    /// 非空图库加入云端时转到既有「新建资料库」表单：保留原图库，指定新空位置下载。
    pub(crate) fn open_cloud_download_welcome(&mut self, cx: &mut Context<Self>) {
        self.open_welcome(true);
        let lib_name = self.lib.as_ref().map(|info| info.name.clone());
        if let Some(w) = self.welcome.as_mut() {
            w.mode_new = true;
            w.created_new = false;
            w.busy = false;
            w.error = None;
            w.ext_guide = None;
            w.place_menu_open = false;
            w.name_dirty = false;
            w.name_input = None;
            w.name_sub = None;
            if let Some(name) = lib_name.filter(|name| !name.trim().is_empty()) {
                w.name_text = name;
            }
        }
        cx.notify();
    }

    /// 将待下载的云端目标填入会话表单（凭据只在内存），然后启动加入并下载。
    pub(crate) fn cloud_sync_resume_pending_download(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.pending_cloud_join.take() else {
            return;
        };
        let Some(expected_root) = self.pending_cloud_join_root.take() else {
            return;
        };
        let expected_library_id = self.pending_cloud_join_expected.take();
        let Some(info) = self.lib.clone().filter(|_| !self.is_fake) else {
            return;
        };
        if expected_root != info.root {
            return;
        }
        self.cloud_sync.provider = target.provider;
        self.cloud_sync.endpoint = target.endpoint.clone();
        self.cloud_sync.bucket = target.bucket.clone();
        self.cloud_sync.region = target.region.clone();
        self.cloud_sync.prefix = target.prefix.clone();
        self.cloud_sync.username = target.username.clone();
        self.cloud_sync.secret = target.secret.clone();
        self.cloud_sync.session_token = target.session_token.clone().unwrap_or_default();
        self.sync_cloud_sync_inputs(window, cx);
        self.cloud_sync.confirm_action = None;
        self.cloud_sync.confirm_disconnect = false;
        self.cloud_sync_start_run_expected(
            CloudSyncAction::Join,
            Some(target),
            expected_library_id,
            cx,
        );
    }

}
