//! 设置 › 云同步：首次连接同步范围（先选再传）与运行态范围/首次同步操作。

use super::*;

impl AppView {
    // ---------- 首次连接同步范围（先选再传） ----------

    /// 勾选/取消某分类（首次选择页与稍后设置页）。
    pub(super) fn cloud_sync_scope_toggle(
        &mut self,
        category: ScopeCategory,
        cx: &mut Context<Self>,
    ) {
        if self.cloud_sync.scope.toggle(category) {
            if category == ScopeCategory::Videos {
                let enabled = self.cloud_sync.enabled;
                let paused = self.cloud_sync.paused;
                let sync_videos = self.cloud_sync.scope.selection.videos;
                self.cloud_sync_set_options(enabled, paused, sync_videos, cx);
            }
            cx.notify();
        }
    }

    /// 「稍后设置」：记住勾选并保留连接，重启不自动传；选择状态持久化待接第一批接口。
    pub(super) fn cloud_sync_scope_later(&mut self, cx: &mut Context<Self>) {
        if self.cloud_sync.scope.defer() {
            // TODO(第一批接口): 派发持久化「selection + deferred=true + started=false」。
            self.window_controls.cloud_sync_ui.scene = CloudSyncScene::ScopeDeferred;
            cx.notify();
        }
    }

    /// 从稍后设置返回选择页（保留勾选）。
    pub(super) fn cloud_sync_scope_reopen(&mut self, cx: &mut Context<Self>) {
        if self.cloud_sync.scope.reopen() {
            self.window_controls.cloud_sync_ui.scene = CloudSyncScene::ScopeChoose;
            cx.notify();
        }
    }

    /// 容量不未知/不足时的修复按钮：未知→重新获取配额；不足→取消选择视频。
    pub(super) fn cloud_sync_scope_fix(&mut self, cx: &mut Context<Self>) {
        match self.cloud_sync.scope.fix() {
            ScopeFixOutcome::RefreshQuota => {
                // TODO(第一批接口): 派发容量/配额刷新作业（成功后 `scope.apply_quota`）。
            }
            ScopeFixOutcome::DroppedVideos => {
                let enabled = self.cloud_sync.enabled;
                let paused = self.cloud_sync.paused;
                self.cloud_sync_set_options(enabled, paused, false, cx);
            }
            ScopeFixOutcome::Noop => {}
        }
        cx.notify();
    }

    /// 显式「开始同步」：仅在已勾选且容量允许时生效；未知容量允许手动开始。
    pub(super) fn cloud_sync_scope_start(&mut self, cx: &mut Context<Self>) {
        let Some(selection) = self.cloud_sync.scope.start() else {
            return;
        };
        self.window_controls.cloud_sync_ui.scene = CloudSyncScene::Running;
        // 视频选择与既有 `sync_videos` 开关保持单一真相；图像/剪藏选择与开始状态由第一批落盘。
        let enabled = self.cloud_sync.enabled;
        let paused = self.cloud_sync.paused;
        self.cloud_sync_set_options(enabled, paused, selection.videos, cx);
        // TODO(第一批接口): 派发 `CloudSyncScopeStart { target, selection }` 并持久化
        // started=true；在此之前不得调用任何会绕过范围的同步派发。
        cx.notify();
    }

    /// 运行态回看/调整已开始的范围（勾选变化后持久化由第一批接口承接）。
    pub(super) fn cloud_sync_scope_adjust_started(
        &mut self,
        category: ScopeCategory,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.cloud_sync.scope.adjust_started(category, on) {
            return;
        }
        if category == ScopeCategory::Videos {
            let enabled = self.cloud_sync.enabled;
            let paused = self.cloud_sync.paused;
            self.cloud_sync_set_options(enabled, paused, on, cx);
        }
        // TODO(第一批接口): 派发范围调整持久化（增量上传；取消勾选不误删云端已有）。
        cx.notify();
    }

    /// 首次同步区块的暂停/继续（复用现有安全暂停边界）。
    pub(super) fn cloud_sync_scope_pause_resume(&mut self, cx: &mut Context<Self>) {
        self.cloud_sync_toggle_pause(cx);
    }
}
