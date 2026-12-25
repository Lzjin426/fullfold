//! 云同步范围显式开始 / 稍后设置 / 容量请求（`app::cloud_sync` 的细分模块）。

#![cfg(not(target_family = "wasm"))]

use gpui::Context;

use crate::bg::cloud_sync_msgs::CloudSyncJob;
use crate::state::cloud_sync::CloudSyncTrigger;
use crate::*;

impl AppView {
    /// 明确开始同步：按所选范围开启并立即同步（需已保存连接）。
    pub(crate) fn cloud_sync_start_sync(
        &mut self,
        scope: fullfold_core::sync::SyncScope,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.cloud_sync_target() else {
            return;
        };
        let generation = target.library_gen;
        if !self.cloud_sync.mark_sync_started(generation, true) {
            return;
        }
        self.cloud_sync.test_feedback = None;
        self.cloud_sync.sync_scope = scope;
        self.cloud_sync.sync_videos = scope.videos;
        self.cloud_sync.recompute_status();
        self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncStartScope { target, scope }));
        cx.notify();
    }

    /// 「稍后设置」：记住勾选但不开始同步（零上传；重启后仍需用户明确开始）。
    pub(crate) fn cloud_sync_defer_scope(
        &mut self,
        scope: fullfold_core::sync::SyncScope,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.cloud_sync_target() else {
            return;
        };
        self.cloud_sync.sync_scope = scope;
        self.cloud_sync.sync_videos = scope.videos;
        self.cloud_sync.recompute_status();
        self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncDeferScope { target, scope }));
        cx.notify();
    }

    /// 更新范围勾选：已开始则按新范围同步；未开始则记住选择（稍后设置）。
    pub(crate) fn cloud_sync_set_scope(
        &mut self,
        scope: fullfold_core::sync::SyncScope,
        cx: &mut Context<Self>,
    ) {
        if self.cloud_sync.scope_started() {
            self.cloud_sync_start_sync(scope, cx);
        } else {
            self.cloud_sync_defer_scope(scope, cx);
        }
    }

    /// 请求容量统计与预计上传（本地同步返回，远端未知为 None）。
    pub(crate) fn cloud_sync_request_capacity(
        &mut self,
        scope: fullfold_core::sync::SyncScope,
        cx: &mut Context<Self>,
    ) {
        if let Some(target) = self.cloud_sync_target() {
            self.cloud_sync.capacity_loading = true;
            self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncCapacity { target, scope }));
            cx.notify();
        }
    }

}
