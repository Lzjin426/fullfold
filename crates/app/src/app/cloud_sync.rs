//! 云同步界面接线（M3a）：任务派发、消息应用、定时/防抖/前台触发与代次隔离。
#![allow(dead_code)]
//! 不画任何设置页/阅读器 UI；所有联网都在 `bg` 云同步线程。

use crate::bg::cloud_sync_msgs::{CloudSyncJob, CloudSyncMsg};
use crate::state::cloud_sync::{
    cloud_now_ms, CloudConnectionConfig, CloudForegroundAction, CloudLibraryTarget, CloudSecret,
    CloudSyncStatus, CloudSyncTrigger, TestFeedback, LOCAL_CHANGE_DEBOUNCE_MS,
};
use crate::*;

impl AppView {
    pub(crate) fn cloud_sync_target(&self) -> Option<CloudLibraryTarget> {
        if self.fake_backend {
            return None;
        }
        let lib = self.lib.as_ref()?;
        Some(CloudLibraryTarget {
            library_gen: self.cloud_sync.library_gen,
            root: lib.root.clone(),
            library_id: lib.id.clone(),
        })
    }

    /// 图库打开/切换后启动云同步：重置代次、取消旧定时器并发起本地刷新。
    pub(crate) fn cloud_sync_start_for_library(&mut self, library_id: String) {
        if let Some(previous) = self.cloud_sync.library_id.clone() {
            if previous != library_id {
                crate::bg::cloud_sync::clear_library_progress(
                    crate::edition::current(),
                    &previous,
                );
            }
        }
        self.cloud_sync.reset_for_library(Some(library_id));
        self.cloud_sync_reset_ui_for_library();
        if let Some(target) = self.cloud_sync_target() {
            self.cloud_sync.library_gen = target.library_gen;
            self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncDeployLoad {
                target: target.clone(),
            }));
            self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncRefresh { target }));
        }
    }

    /// 退出/关窗前停止定时检查并取消后台在飞同步（有界等待旧线程退出）。
    pub(crate) fn cloud_sync_prepare_exit(&mut self) {
        self.cloud_sync.stop_timers();
        self.cloud_sync_deploy_on_exit();
        if let Some(target) = self.cloud_sync_target() {
            self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncStop { target }));
        }
    }

    /// M3b 用：侧栏状态点数据。
    pub(crate) fn cloud_sidebar_indicator(&self) -> crate::state::cloud_sync::CloudSidebarIndicator {
        self.cloud_sync.sidebar_indicator()
    }

    /// 当前是否有可派发云同步任务的真实图库（测试/fake 后端为否）。
    pub(crate) fn cloud_sync_available(&self) -> bool {
        self.cloud_sync_target().is_some()
    }

    // ---------- M3b/M3c 可调用的派发入口 ----------

    /// 刷新当前库连接/状态/日志/冲突（零网络请求）。
    pub(crate) fn cloud_sync_refresh(&mut self, cx: &mut Context<Self>) {
        if let Some(target) = self.cloud_sync_target() {
            self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncRefresh { target }));
            cx.notify();
        }
    }

    /// 测试连接（基础地址、密钥、权限；结果写入 `test_feedback`）。
    pub(crate) fn cloud_sync_test_connection(
        &mut self,
        config: CloudConnectionConfig,
        secret: CloudSecret,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.cloud_sync_target() else {
            return;
        };
        let generation = target.library_gen;
        if !self.cloud_sync.mark_test_started(generation) {
            return;
        }
        self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncTest {
            target,
            config,
            secret,
        }));
        cx.notify();
    }

    /// 保存连接配置与系统凭据，并立即触发首次/后续同步。
    pub(crate) fn cloud_sync_save_connection(
        &mut self,
        config: CloudConnectionConfig,
        secret: CloudSecret,
        sync_videos: bool,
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
        self.cloud_sync.recompute_status();
        self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncSaveConnection {
            target,
            config,
            secret,
            sync_videos,
        }));
        cx.notify();
    }

    /// 手动立即同步（尊重暂停；重置退避立即尝试）。
    pub(crate) fn cloud_sync_sync_now(&mut self, cx: &mut Context<Self>) {
        if !self.cloud_sync.can_manual_sync() {
            return;
        }
        self.cloud_sync_dispatch_sync(cx, true);
    }

    /// 修改同步开关 / 暂停 / 视频开关（关闭或暂停后零网络请求；切换后按需同步）。
    pub(crate) fn cloud_sync_set_options(
        &mut self,
        enabled: bool,
        paused: bool,
        sync_videos: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.cloud_sync_target() else {
            return;
        };
        let generation = target.library_gen;
        let changed = enabled != self.cloud_sync.enabled
            || paused != self.cloud_sync.paused
            || sync_videos != self.cloud_sync.sync_videos;
        let will_sync = changed
            && enabled
            && !paused
            && self.cloud_sync.connection.is_some()
            && self.cloud_sync.is_current_library(generation);
        self.cloud_sync.enabled = enabled;
        self.cloud_sync.paused = paused;
        self.cloud_sync.sync_videos = sync_videos;
        if will_sync {
            let _ = self.cloud_sync.mark_sync_started(generation, true);
        } else if !enabled || paused {
            self.cloud_sync.syncing = false;
        }
        if !enabled || paused {
            self.cloud_sync.stop_timers();
        }
        self.cloud_sync.recompute_status();
        self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncSetOptions {
            target,
            enabled,
            paused,
            sync_videos,
        }));
        cx.notify();
    }

    /// 断开连接（删除本地连接配置与系统凭据，保留图库与云端数据）。
    pub(crate) fn cloud_sync_disconnect(&mut self, cx: &mut Context<Self>) {
        let Some(target) = self.cloud_sync_target() else {
            return;
        };
        self.cloud_sync.stop_timers();
        self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncDisconnect { target }));
        cx.notify();
    }

    /// 仅刷新待处理冲突列表。
    pub(crate) fn cloud_sync_request_conflicts(&mut self, cx: &mut Context<Self>) {
        if let Some(target) = self.cloud_sync_target() {
            self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncConflicts { target }));
            cx.notify();
        }
    }

    /// 读取一条冲突详情（记录全文 + 词级差异，M3c 冲突卡用）。
    pub(crate) fn cloud_sync_request_conflict_detail(
        &mut self,
        id: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(target) = self.cloud_sync_target() {
            self.cloud_sync.mark_conflict_detail_started(id.clone());
            self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncConflictDetail {
                target,
                id,
            }));
            cx.notify();
        }
    }

    /// 渲染期按需请求冲突详情（不触发额外 notify，避免渲染循环）。
    pub(crate) fn cloud_sync_ensure_conflict_detail(&mut self, id: String) {
        if self.cloud_sync.conflict_detail_for.as_deref() == Some(id.as_str()) {
            return;
        }
        if let Some(target) = self.cloud_sync_target() {
            self.cloud_sync.mark_conflict_detail_started(id.clone());
            self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncConflictDetail {
                target,
                id,
            }));
        }
    }

    /// 只读预览某历史提交里当前文章的正文（结果写入 `history_previews`）。
    pub(crate) fn cloud_sync_request_version_preview(
        &mut self,
        commit: String,
        item_id: String,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.cloud_sync_target() else {
            return;
        };
        self.bg
            .send(Job::CloudSync(CloudSyncJob::CloudSyncVersionPreview {
                target,
                commit,
                item_id,
            }));
        cx.notify();
    }

    /// 解决冲突并触发同步收敛。
    pub(crate) fn cloud_sync_resolve_conflict(
        &mut self,
        id: String,
        choice: fullfold_core::sync::ConflictChoice,
        cx: &mut Context<Self>,
    ) {
        if let Some(target) = self.cloud_sync_target() {
            self.cloud_sync.last_conflict_error = None;
            self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncResolveConflict {
                target,
                id,
                choice,
            }));
            cx.notify();
        }
    }

    /// 撤销 10 秒内的冲突解决。
    pub(crate) fn cloud_sync_undo_resolution(&mut self, token: String, cx: &mut Context<Self>) {
        if let Some(target) = self.cloud_sync_target() {
            self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncUndoResolution { target, token }));
            cx.notify();
        }
    }

    /// 读取版本历史（`remote = true` 走远端提交链；`false` 仅本地索引）。
    pub(crate) fn cloud_sync_request_history(&mut self, remote: bool, cx: &mut Context<Self>) {
        let Some(target) = self.cloud_sync_target() else {
            return;
        };
        let generation = target.library_gen;
        if !self.cloud_sync.mark_history_started(generation) {
            return;
        }
        self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncHistory { target, remote }));
        cx.notify();
    }

    /// 恢复到指定历史版本（写新提交，保留旧历史）。
    pub(crate) fn cloud_sync_restore_version(&mut self, commit: String, cx: &mut Context<Self>) {
        let Some(target) = self.cloud_sync_target() else {
            return;
        };
        let generation = target.library_gen;
        if !self.cloud_sync.mark_sync_started(generation, true) {
            return;
        }
        self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncRestoreVersion { target, commit }));
        cx.notify();
    }

    /// 按需下载指定条目的视频原文件。
    pub(crate) fn cloud_sync_download_video(&mut self, item_id: String, cx: &mut Context<Self>) {
        if let Some(target) = self.cloud_sync_target() {
            self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncDownloadVideo { target, item_id }));
            cx.notify();
        }
    }

    // ---------- 自部署服务端（M3b 设置页 / M4b2b 部署向导入口） ----------

    /// 探测自部署服务健康状态（`GET /v1/health`；结果写入 `selfhost_health` / `selfhost_error`）。
    pub(crate) fn cloud_sync_self_hosted_health(&mut self, url: String, cx: &mut Context<Self>) {
        if let Some(target) = self.cloud_sync_target() {
            self.cloud_sync.selfhost_error = None;
            self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncSelfHostedHealth { target, url }));
            cx.notify();
        }
    }

    /// 用一次性配对码连接已有自部署服务端；成功后自动写入系统凭据存储并建立连接。
    pub(crate) fn cloud_sync_self_hosted_pair(
        &mut self,
        url: String,
        pairing_code: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(target) = self.cloud_sync_target() {
            self.cloud_sync.selfhost_error = None;
            self.bg
                .send(Job::CloudSync(CloudSyncJob::CloudSyncSelfHostedPair {
                    target,
                    url,
                    pairing_code,
                }));
            cx.notify();
        }
    }

    /// 部署向导首次初始化自部署服务端；成功后自动写入系统凭据存储并建立连接。
    pub(crate) fn cloud_sync_self_hosted_setup(
        &mut self,
        url: String,
        setup_token: String,
        cx: &mut Context<Self>,
    ) {
        if let Some(target) = self.cloud_sync_target() {
            self.cloud_sync.selfhost_error = None;
            self.bg
                .send(Job::CloudSync(CloudSyncJob::CloudSyncSelfHostedSetup {
                    target,
                    url,
                    setup_token,
                }));
            cx.notify();
        }
    }

    /// 为当前已连接的自部署服务端生成一次性配对码（结果写入 `pairing_code`）。
    pub(crate) fn cloud_sync_create_pairing_code(&mut self, cx: &mut Context<Self>) {
        if let Some(target) = self.cloud_sync_target() {
            self.cloud_sync.selfhost_error = None;
            self.bg
                .send(Job::CloudSync(CloudSyncJob::CloudSyncCreatePairingCode { target }));
            cx.notify();
        }
    }

    /// 显式显示当前自部署连接密钥（仅用户操作；下次快照刷新或隐藏即清除）。
    pub(crate) fn cloud_sync_reveal_connection_key(&mut self, cx: &mut Context<Self>) {
        if let Some(target) = self.cloud_sync_target() {
            self.cloud_sync.selfhost_error = None;
            self.bg
                .send(Job::CloudSync(CloudSyncJob::CloudSyncRevealConnectionKey { target }));
            cx.notify();
        }
    }

    /// 隐藏已显式显示的连接密钥。
    pub(crate) fn cloud_sync_hide_revealed_key(&mut self, cx: &mut Context<Self>) {
        self.cloud_sync.hide_revealed_connection_key();
        cx.notify();
    }

    // ---------- 本地改动防抖 ----------

    /// 任何本地图库写入完成后调用：标记待同步并在约 1.5 秒防抖后自动同步一次。
    pub(crate) fn cloud_sync_note_local_change(&mut self, cx: &mut Context<Self>) {
        if self.fake_backend || self.lib.is_none() {
            return;
        }
        if !self.cloud_sync.note_local_change() {
            cx.notify();
            return;
        }
        cx.notify();
        self.cloud_sync_schedule_debounce(cx, LOCAL_CHANGE_DEBOUNCE_MS);
    }

    /// 安排一次本地改动防抖回调；新令牌会使旧回调失效。
    fn cloud_sync_schedule_debounce(&mut self, cx: &mut Context<Self>, delay_ms: u64) {
        let token = self.cloud_sync.next_debounce_token();
        let generation = self.cloud_sync.local_change_generation;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(delay_ms))
                .await;
            let _ = this.update(cx, |this, cx| {
                let now = cloud_now_ms();
                if this.cloud_sync.debounce_token_matches(token)
                    && this.cloud_sync.should_flush_local_change(generation, now)
                {
                    this.cloud_sync_dispatch_sync(cx, false);
                }
            });
        })
        .detach();
    }

    // ---------- 定时 / 前台触发 ----------

    fn cloud_sync_dispatch_sync(&mut self, cx: &mut Context<Self>, manual: bool) -> bool {
        let now = cloud_now_ms();
        if !self.cloud_sync.scope_started() {
            return false;
        }
        let Some(target) = self.cloud_sync_target() else {
            return false;
        };
        let generation = target.library_gen;
        let allowed = if manual {
            self.cloud_sync.can_manual_sync()
        } else {
            self.cloud_sync.can_auto_request(now)
        };
        let pending_local_change = self.cloud_sync.pending_local_change;
        let force_full = self.cloud_sync.initial_full_sync_pending;
        let full = manual || pending_local_change || force_full;
        if !allowed {
            return false;
        }
        if full && !self.cloud_sync.mark_sync_started(generation, manual) {
            return false;
        }
        if manual {
            self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncSyncNow { target }));
        } else if full {
            self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncAutoTick {
                target,
                foreground: self.cloud_sync.foreground,
                pending_local_change,
                force_full,
            }));
        } else {
            self.bg.send(Job::CloudSync(CloudSyncJob::CloudSyncTick {
                target,
                foreground: self.cloud_sync.foreground,
            }));
        }
        cx.notify();
        true
    }

    /// 重新安排下一次轻量检查；不满足定时条件时停止（不保留常驻轮询）。
    fn cloud_sync_reschedule_timer(&mut self, cx: &mut Context<Self>) {
        let now = cloud_now_ms();
        let generation = self.cloud_sync.timer_generation_bump();
        let Some(delay_ms) = self.cloud_sync.next_tick_delay_ms(now) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(delay_ms))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.cloud_sync.timer_generation == generation {
                    this.cloud_sync_timer_fired(cx);
                }
            });
        })
        .detach();
    }

    fn cloud_sync_timer_fired(&mut self, cx: &mut Context<Self>) {
        let now = cloud_now_ms();
        if self.cloud_sync.tick_due(now) {
            self.cloud_sync_dispatch_sync(cx, false);
        }
        self.cloud_sync_reschedule_timer(cx);
    }

    /// 窗口回前台/应用激活：触发一次同步；上次为网络错误时清退避立即补同步。
    pub(crate) fn cloud_sync_on_foreground(&mut self, cx: &mut Context<Self>) {
        let now = cloud_now_ms();
        match self.cloud_sync.take_foreground_action(now) {
            Some(CloudForegroundAction::RetryNow) => {
                self.cloud_sync_dispatch_sync(cx, true);
            }
            Some(CloudForegroundAction::SyncNow) => {
                self.cloud_sync_dispatch_sync(cx, false);
            }
            None => {}
        }
        self.cloud_sync_reschedule_timer(cx);
        cx.notify();
    }

    /// 窗口失活/最小化：放慢定时检查（后台间隔），不主动发起请求。
    pub(crate) fn cloud_sync_on_background(&mut self, cx: &mut Context<Self>) {
        self.cloud_sync.set_foreground(false);
        self.cloud_sync_reschedule_timer(cx);
    }

    // ---------- M3c 阅读器 / 历史弹窗联动 ----------

    // ---------- 消息处理 ----------

    pub(crate) fn handle_cloud_sync_message(
        &mut self,
        msg: CloudSyncMsg,
        cx: &mut Context<Self>,
    ) {
        match msg {
            CloudSyncMsg::CloudSyncProgress {
                library_gen,
                progress,
            } => {
                if self.cloud_sync.apply_progress(library_gen, progress) {
                    cx.notify();
                }
            }
            CloudSyncMsg::CloudSyncSnapshot(update) => {
                let trigger = update.trigger;
                let first_refresh =
                    trigger == CloudSyncTrigger::Refresh && !self.cloud_sync.initial_refresh_done;
                let applied = self.cloud_sync.apply_update(update, cloud_now_ms());
                if !applied {
                    return;
                }
                self.cloud_sync_after_snapshot(trigger, cx);
                if trigger == CloudSyncTrigger::Disconnect && !self.cloud_sync.connected() {
                    self.cloud_sync.stop_timers();
                }
                let mut dispatched = false;
                if first_refresh
                    && self.cloud_sync.connected()
                    && self.cloud_sync.enabled
                    && !self.cloud_sync.paused
                    && !self.cloud_sync.syncing
                {
                    dispatched = self.cloud_sync_dispatch_sync(cx, false);
                }
                // 连接已落盘但部署完成回包先到（或快照先于完成回包）：幂等补派一次首次全量同步。
                if !dispatched && self.cloud_sync.has_pending_deploy_sync() {
                    dispatched = self.cloud_sync_flush_deploy_sync(cx);
                }
                if !dispatched {
                    if let Some(delay) = self.cloud_sync.followup_delay_ms(cloud_now_ms()) {
                        self.cloud_sync_schedule_debounce(cx, delay);
                    }
                }
                self.cloud_sync_reschedule_timer(cx);
            }
            CloudSyncMsg::CloudSyncCapacity { library_gen, result } => {
                if self.cloud_sync.is_current_library(library_gen) {
                    self.cloud_sync.capacity = result.ok();
                    cx.notify();
                }
            }
            CloudSyncMsg::CloudSyncTestResult {
                library_gen,
                result,
            } => {
                let ui_result = result.clone();
                if self.cloud_sync.apply_test_result(library_gen, result) {
                    self.cloud_sync_after_test_result(&ui_result, cx);
                }
            }
            CloudSyncMsg::CloudSyncConflictDetail {
                library_gen,
                id,
                result,
            } => {
                if self
                    .cloud_sync
                    .apply_conflict_detail_for(library_gen, &id, result)
                {
                    cx.notify();
                }
            }
            CloudSyncMsg::CloudSyncResolveResult {
                library_gen,
                id,
                result,
            } => {
                let resolving_item = self.cloud_sync.conflict_resolving_item.clone();
                let ok = result.is_ok();
                if self.cloud_sync.apply_resolve_result(library_gen, result) {
                    if ok {
                        let detail = self
                            .cloud_sync
                            .conflict_detail
                            .take()
                            .filter(|detail| detail.record.id == id);
                        let item_id = resolving_item.or_else(|| {
                            self.cloud_sync
                                .open_conflicts
                                .iter()
                                .find(|conflict| conflict.id == id)
                                .map(|conflict| conflict.item_id.clone())
                        });
                        if let Some(detail) = detail {
                            self.cloud_sync.begin_conflict_card_exit(
                                detail,
                                web_time::Instant::now(),
                                self.reduce_motion_or_ui_off(cx),
                            );
                        }
                        self.cloud_sync.conflict_undo_item = item_id.clone();
                        self.cloud_sync.conflict_diff_expanded = false;
                        if let Some(item_id) = item_id.as_deref() {
                            self.reload_reader_article_after_sync(item_id, cx);
                        }
                        self.start_conflict_undo_countdown(cx);
                    }
                    cx.notify();
                }
            }
            CloudSyncMsg::CloudSyncUndoResult {
                library_gen,
                result,
                ..
            } => {
                let ok = matches!(result, Ok(true));
                let pending_item = self.cloud_sync.conflict_undo_item.clone();
                if self.cloud_sync.apply_undo_result(library_gen, result) {
                    if ok {
                        self.cloud_sync.conflict_exit_detail = None;
                        self.cloud_sync.conflict_exit_anim.jump(0.0);
                        self.cloud_sync.conflict_detail = None;
                        self.cloud_sync.conflict_detail_for = None;
                        if let Some(item_id) = pending_item.as_deref() {
                            self.reload_reader_article_after_sync(item_id, cx);
                        }
                        if let Some(id) = self
                            .cloud_sync
                            .open_conflicts
                            .iter()
                            .find(|conflict| {
                                self.clip_reader
                                    .as_ref()
                                    .is_some_and(|clip| clip.id == conflict.item_id)
                            })
                            .map(|conflict| conflict.id.clone())
                        {
                            self.cloud_sync_ensure_conflict_detail(id);
                        }
                    } else if let Some(message) = self.cloud_sync.last_conflict_error.clone() {
                        self.show_notice(message);
                        self.cloud_sync.last_conflict_error = None;
                    }
                    cx.notify();
                }
            }
            CloudSyncMsg::CloudSyncHistory {
                library_gen,
                result,
                ..
            } => {
                if self.cloud_sync.apply_history(library_gen, result) {
                    self.cloud_sync.settle_history_selection(cloud_now_ms());
                    self.request_selected_history_preview(cx);
                    cx.notify();
                }
            }
            CloudSyncMsg::CloudSyncVersionPreview {
                library_gen,
                commit,
                result,
            } => {
                if self
                    .cloud_sync
                    .apply_version_preview(library_gen, commit, result)
                {
                    cx.notify();
                }
            }
            CloudSyncMsg::CloudSyncRestoreResult {
                library_gen,
                commit,
                result,
            } => {
                let ok = result.is_ok();
                if self
                    .cloud_sync
                    .apply_restore_result(library_gen, commit, result)
                {
                    if ok {
                        if let Some(item_id) = self
                            .cloud_sync
                            .history_article_id
                            .clone()
                            .or_else(|| self.clip_reader.as_ref().map(|clip| clip.id.clone()))
                        {
                            self.reload_reader_article_after_sync(&item_id, cx);
                        }
                        if self.cloud_sync_available() {
                            self.cloud_sync_request_history(true, cx);
                        }
                    } else if let Some(message) = self.cloud_sync.history_action_error.clone() {
                        // 恢复失败只在弹窗内联显示，不重复弹窗打扰。
                        let _ = message;
                    }
                    cx.notify();
                }
            }
            CloudSyncMsg::CloudSyncVideoDownload {
                library_gen,
                item_id,
                result,
            } => {
                self.cloud_sync
                    .apply_video_download(library_gen, item_id, result);
            }
            CloudSyncMsg::CloudSyncSelfHostedHealth {
                library_gen,
                result,
                ..
            } => {
                let ui_result = result.clone();
                if self.cloud_sync.apply_selfhost_health(library_gen, result) {
                    self.cloud_sync_after_health_result(&ui_result, cx);
                    cx.notify();
                }
            }
            CloudSyncMsg::CloudSyncSelfHostedPair {
                library_gen,
                url,
                result,
            } => match result {
                Ok(connection_key) => {
                    if self.cloud_sync.is_current_library(library_gen) {
                        self.cloud_sync.selfhost_error = None;
                        let config = CloudConnectionConfig::new_self_hosted("自部署", url);
                        let secret = CloudSecret::self_hosted(connection_key);
                        let sync_videos = self.cloud_sync.sync_videos;
                        self.cloud_sync_save_connection(config, secret, sync_videos, cx);
                    }
                }
                Err(message) => {
                    if self.cloud_sync.apply_selfhost_error(library_gen, message.clone()) {
                        self.cloud_sync_after_pair_error(message, cx);
                        cx.notify();
                    }
                }
            },
            CloudSyncMsg::CloudSyncSelfHostedSetup {
                library_gen,
                url,
                result,
            } => match result {
                Ok(connection_key) => {
                    if self.cloud_sync.is_current_library(library_gen) {
                        self.cloud_sync.selfhost_error = None;
                        let config = CloudConnectionConfig::new_self_hosted("自部署", url);
                        let secret = CloudSecret::self_hosted(connection_key);
                        let sync_videos = self.cloud_sync.sync_videos;
                        self.cloud_sync_save_connection(config, secret, sync_videos, cx);
                    }
                }
                Err(message) => {
                    if self.cloud_sync.apply_selfhost_error(library_gen, message) {
                        cx.notify();
                    }
                }
            },
            CloudSyncMsg::CloudSyncCreatePairingCode { library_gen, result } => {
                let ok = result.is_ok();
                if self.cloud_sync.apply_pairing_code(library_gen, result) {
                    self.cloud_sync_after_pairing_code(ok, cx);
                    cx.notify();
                }
            }
            CloudSyncMsg::CloudSyncRevealConnectionKey { library_gen, result } => {
                let ok = result.is_ok();
                if self.cloud_sync.apply_reveal_connection_key(library_gen, result) {
                    self.cloud_sync_after_reveal_key(ok, cx);
                    cx.notify();
                }
            }
            msg @ (CloudSyncMsg::CloudSyncDeployProgress { .. }
            | CloudSyncMsg::CloudSyncDeployPaused { .. }
            | CloudSyncMsg::CloudSyncDeployFinished { .. }
            | CloudSyncMsg::CloudSyncDeployCheckpoint { .. }) => {
                self.handle_deploy_cloud_sync_message(msg, cx);
            }
        }
    }

    /// 供调试/测试读取当前状态名的辅助（不参与渲染）。
    #[allow(dead_code)]
    pub(crate) fn cloud_sync_status(&self) -> &CloudSyncStatus {
        &self.cloud_sync.status
    }

    /// 供测试构造失败反馈的最小入口。
    #[allow(dead_code)]
    pub(crate) fn cloud_sync_set_feedback(&mut self, feedback: Option<TestFeedback>) {
        self.cloud_sync.test_feedback = feedback;
    }
}
