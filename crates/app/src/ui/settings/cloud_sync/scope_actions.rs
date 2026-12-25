//! 设置 › 云同步：首次连接同步范围（先选再传）与运行态范围/首次同步操作。
//!
//! 真实接线第一批底层：`app::cloud_sync_scope` 的显式开始门（`cloud_sync_start_sync`）、
//! 稍后设置持久化（`cloud_sync_defer_scope`）、范围调整（`cloud_sync_set_scope`）与
//! 容量/预计上传查询（`cloud_sync_request_capacity`）。开始前零上传由底层门保证，
//! 界面不提供绕过入口；暂停/继续复用现有安全暂停边界。

use super::*;

/// 分类 → 核心 `SyncScope` 字段位。
fn scope_with(selection: ScopeSelection, category: ScopeCategory, on: bool) -> ScopeSelection {
    let mut next = selection;
    next.set(category, on);
    next
}

impl AppView {
    /// 勾选/取消某分类（首次选择页）：乐观更新并查询真实容量/预计上传，不触发上传。
    pub(super) fn cloud_sync_scope_toggle(
        &mut self,
        category: ScopeCategory,
        cx: &mut Context<Self>,
    ) {
        if self.window_controls.cloud_sync_ui.scene != CloudSyncScene::ScopeChoose {
            return;
        }
        let selection = self.cloud_sync.sync_scope;
        let next = scope_with(selection, category, !selection.get(category));
        self.cloud_sync.set_local_scope(next);
        self.cloud_sync_request_capacity(next, cx);
    }

    /// 「稍后设置」：调用底层持久化勾选与 `Deferred` 门（零上传，重启不自动传）。
    /// 空选择时底层为 `NotStarted`（fail-closed），界面留在选择页提示至少选一类。
    pub(super) fn cloud_sync_scope_later(&mut self, cx: &mut Context<Self>) {
        let selection = self.cloud_sync.sync_scope;
        self.cloud_sync_defer_scope(selection, cx);
        if selection.any_selected() {
            self.cloud_sync.sync_start = fullfold_core::sync::SyncStartState::Deferred;
            self.window_controls.cloud_sync_ui.scene = CloudSyncScene::ScopeDeferred;
        } else {
            self.cloud_sync.sync_start = fullfold_core::sync::SyncStartState::NotStarted;
            self.window_controls.cloud_sync_ui.scene = CloudSyncScene::ScopeChoose;
        }
        self.cloud_sync.recompute_status();
        cx.notify();
    }

    /// 从稍后设置返回选择页（保留勾选；底层仍为 `Deferred`，只有点「开始同步」才放行）。
    pub(super) fn cloud_sync_scope_reopen(&mut self, cx: &mut Context<Self>) {
        let selection = self.cloud_sync.sync_scope;
        self.window_controls.cloud_sync_ui.scene = CloudSyncScene::ScopeChoose;
        self.cloud_sync_request_capacity(selection, cx);
    }

    /// 容量提示旁修复：未知→重新查询真实容量；不足→取消选择视频并重算预计上传。
    pub(super) fn cloud_sync_scope_fix(&mut self, cx: &mut Context<Self>) {
        let eval = self.cloud_sync.scope_view().evaluation();
        if !eval.show_fix {
            return;
        }
        if eval.unknown {
            self.cloud_sync.capacity_loading = true;
            let selection = self.cloud_sync.sync_scope;
            self.cloud_sync_request_capacity(selection, cx);
        } else {
            let next = scope_with(self.cloud_sync.sync_scope, ScopeCategory::Videos, false);
            self.cloud_sync.set_local_scope(next);
            self.cloud_sync_request_capacity(next, cx);
        }
        cx.notify();
    }

    /// 显式「开始同步」：校验勾选/容量后调用底层唯一放行门（持久化 `Started` 并开始同步）。
    pub(super) fn cloud_sync_scope_start(&mut self, cx: &mut Context<Self>) {
        let view = self.cloud_sync.scope_view();
        if !view.evaluation().can_start {
            return;
        }
        let selection = self.cloud_sync.sync_scope;
        self.cloud_sync_start_sync(selection, cx);
        self.cloud_sync.sync_start = fullfold_core::sync::SyncStartState::Started;
        self.cloud_sync.recompute_status();
        self.window_controls.cloud_sync_ui.scene = CloudSyncScene::Running;
        cx.notify();
    }

    /// 运行态回看/调整已开始的范围：调用底层 `set_scope` 持久化并按新范围同步（不误删云端）。
    pub(super) fn cloud_sync_scope_adjust_started(
        &mut self,
        category: ScopeCategory,
        on: bool,
        cx: &mut Context<Self>,
    ) {
        let view = self.cloud_sync.scope_view();
        if !view.started() || view.selection.get(category) == on {
            return;
        }
        let next = scope_with(view.selection, category, on);
        if next.none_selected() {
            // 运行态就地拦截：至少保留一类；不乐观清空、不派发空范围。
            self.show_notice("请至少保留一类同步内容。".to_string());
            cx.notify();
            return;
        }
        self.cloud_sync_set_scope(next, cx);
        self.cloud_sync_request_capacity(next, cx);
    }

    /// 首次同步区块的暂停/继续：空间不足阻塞且未暂停时走手动重试（清退避、不改 paused）；
    /// 真实暂停态/正常同步中才切换既有安全暂停边界。
    pub(super) fn cloud_sync_scope_pause_resume(&mut self, cx: &mut Context<Self>) {
        let blocked = self.cloud_sync.status == CloudSyncStatus::QuotaFull;
        match scope_pause_action(blocked, self.cloud_sync.paused) {
            ScopePauseAction::RetryNow => self.cloud_sync_sync_now(cx),
            ScopePauseAction::TogglePause => self.cloud_sync_toggle_pause(cx),
        }
    }
}
