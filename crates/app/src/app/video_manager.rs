//! 离线视频管理弹窗（方案 A）交互动作：开关、筛选/排序、选择集合、确认层、后台释放与离场动画。

use std::collections::BTreeSet;

use crate::api::{DiskSpaceReport, ItemId, VideoReleaseOutcome, VideoReleaseTarget};
use crate::state::video_manager::{
    PendingVideoRemoval, VideoKey, VideoManagerConfirmKeyAction, VideoManagerKeyAction,
    VideoReleaseConfirm, direct_video_delete_confirm, execute_direct_video_delete,
    release_confirm_body, release_confirm_ok_label, release_confirm_title,
    release_failure_notice, release_success_notice, resolve_release_targets, selected_stats,
    video_key, video_manager_confirm_key_action, video_manager_key_action,
};
use crate::*;

impl AppView {
    /// 打开独立居中管理弹窗：清空旧选择、刷新真实磁盘占用并抓焦。
    pub(crate) fn open_video_manager(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.storage.video_manager.open_fresh();
        self.force_request_storage_usage(cx);
        self.video_manager_focus.focus(window, cx);
        cx.notify();
    }

    /// 关闭管理弹窗并还焦到设置页「管理视频…」按钮。
    pub(crate) fn close_video_manager(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.storage.video_manager.close();
        if self.window_controls.settings_tab.is_some() {
            self.manage_videos_focus.focus(window, cx);
        } else {
            self.grid_focus.focus(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn set_video_manager_filter(
        &mut self,
        filter: crate::state::video_manager::VideoManagerFilter,
        cx: &mut Context<Self>,
    ) {
        self.storage.video_manager.filter = filter;
        self.storage.video_manager.info_open = false;
        self.storage.video_manager.info_hovered = false;
        cx.notify();
    }

    pub(crate) fn toggle_video_manager_sort(&mut self, cx: &mut Context<Self>) {
        self.storage.video_manager.sort = self.storage.video_manager.sort.toggled();
        self.storage.video_manager.info_open = false;
        self.storage.video_manager.info_hovered = false;
        cx.notify();
    }

    /// 勾选/取消单条可释放视频；受保护行即使误触也绝不进入选择集合。
    pub(crate) fn toggle_video_manager_selection(
        &mut self,
        item_id: String,
        video_id: String,
        cx: &mut Context<Self>,
    ) {
        let pending = self.storage.video_manager.release_pending();
        let entries = self
            .storage_usage
            .as_ref()
            .map(|report| report.offline_videos.as_slice())
            .unwrap_or(&[]);
        let key = video_key(&item_id, &video_id);
        if !crate::state::video_manager::toggle_selection(
            &mut self.storage.video_manager.selected,
            entries,
            &key,
            pending,
        ) {
            return;
        }
        self.storage.video_manager.info_open = false;
        self.storage.video_manager.info_hovered = false;
        cx.notify();
    }

    /// 全选/取消当前筛选下可见的可释放视频（受保护筛选下为空操作）。
    pub(crate) fn toggle_video_manager_select_all(&mut self, cx: &mut Context<Self>) {
        let pending = self.storage.video_manager.release_pending();
        let filter = self.storage.video_manager.filter;
        let entries = self
            .storage_usage
            .as_ref()
            .map(|report| report.offline_videos.as_slice())
            .unwrap_or(&[]);
        if !crate::state::video_manager::toggle_select_all(
            &mut self.storage.video_manager.selected,
            entries,
            filter,
            pending,
        ) {
            return;
        }
        self.storage.video_manager.info_open = false;
        self.storage.video_manager.info_hovered = false;
        cx.notify();
    }

    /// 当前已选（仅可释放且仍存在的）数量与字节数。
    pub(crate) fn video_manager_selected_stats(&self) -> (usize, u64) {
        let entries = self
            .storage_usage
            .as_ref()
            .map(|report| report.offline_videos.as_slice())
            .unwrap_or(&[]);
        selected_stats(entries, &self.storage.video_manager.selected)
    }

    fn open_video_release_confirm_for_keys(
        &mut self,
        keys: &[VideoKey],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.storage.video_manager.release_pending() || self.storage.video_manager.confirm_open()
        {
            return;
        }
        let Some(stamp) = self.current_library_stamp() else {
            return;
        };
        let entries = self
            .storage_usage
            .as_ref()
            .map(|report| report.offline_videos.as_slice())
            .unwrap_or(&[]);
        let (targets, bytes) = resolve_release_targets(entries, keys);
        if targets.is_empty() {
            return;
        }
        let single_title = if targets.len() == 1 {
            let target = &targets[0];
            entries
                .iter()
                .find(|entry| entry.item_id == target.item_id && entry.video_id == target.video_id)
                .map(|entry| entry.title.clone())
        } else {
            None
        };
        self.storage.video_manager.error = None;
        self.storage.video_manager.info_open = false;
        self.storage.video_manager.info_hovered = false;
        self.storage.video_manager.confirm = Some(VideoReleaseConfirm {
            stamp,
            request_id: 0,
            targets,
            bytes,
            single_title,
            confirm_focused: false,
            busy: false,
            error: None,
            direct: None,
        });
        self.video_manager_cancel_focus.focus(window, cx);
        cx.notify();
    }

    /// 右键菜单 / 阅读器内联菜单「删除本地视频（仅保留封面）」共用入口：
    /// 只打开离线视频管理的同一确认态（默认聚焦取消），确认前绝不调用删除。
    pub(crate) fn open_direct_video_delete_confirm(
        &mut self,
        item_id: String,
        video_id: Option<String>,
        bytes: u64,
        single_title: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.storage.video_manager.release_pending() || self.storage.video_manager.confirm_open()
        {
            return;
        }
        let Some(stamp) = self.current_library_stamp() else {
            return;
        };
        self.storage.video_manager.error = None;
        self.storage.video_manager.confirm = Some(direct_video_delete_confirm(
            stamp,
            item_id,
            video_id,
            bytes,
            single_title,
        ));
        self.video_manager_cancel_focus.focus(window, cx);
        cx.notify();
    }

    /// 单条「释放缓存」：锁定该槽位并打开默认聚焦取消的确认层。
    pub(crate) fn open_video_release_confirm_single(
        &mut self,
        item_id: String,
        video_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_video_release_confirm_for_keys(&[video_key(&item_id, &video_id)], window, cx);
    }

    /// 底部批量操作条：锁定当前全部已选可释放项并打开确认层。
    pub(crate) fn open_video_release_confirm_batch(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys: Vec<VideoKey> = self
            .storage
            .video_manager
            .selected
            .iter()
            .cloned()
            .collect();
        self.open_video_release_confirm_for_keys(&keys, window, cx);
    }

    pub(crate) fn cancel_video_release_confirm(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .storage
            .video_manager
            .confirm
            .as_ref()
            .is_some_and(|confirm| confirm.busy)
        {
            return;
        }
        self.storage.video_manager.confirm = None;
        if self.storage.video_manager.open {
            self.video_manager_focus.focus(window, cx);
        } else {
            self.grid_focus.focus(window, cx);
        }
        cx.notify();
    }

    /// 确认层主操作：再次核对目标集合与当前报告一致后提交后台释放。
    /// 右键/内联菜单直删入口复用同一确认态，确认后统一走 `delete_local_video_keep_poster` 回调。
    pub(crate) fn execute_video_release_confirm(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(confirm) = self.storage.video_manager.confirm.clone() else {
            return;
        };
        if !confirm.can_confirm() || self.storage.video_manager.release_pending() {
            return;
        }
        let stamp = confirm.stamp.clone();
        if self.current_library_stamp().as_deref() != Some(stamp.as_str()) {
            if let Some(confirm) = self.storage.video_manager.confirm.as_mut() {
                confirm.error = Some(crate::i18n::t("资料库已切换，请重新打开确认").to_string());
                confirm.confirm_focused = false;
            }
            cx.notify();
            return;
        }
        if confirm.direct.is_some() {
            self.storage.video_manager.confirm = None;
            self.storage.video_manager.error = None;
            let _ = execute_direct_video_delete(&confirm, |item_id, video_id| {
                self.delete_local_video_keep_poster(item_id, video_id, cx);
            });
            if !self.storage.video_manager.open {
                self.grid_focus.focus(window, cx);
            }
            cx.notify();
            return;
        }
        let entries = self
            .storage_usage
            .as_ref()
            .map(|report| report.offline_videos.as_slice())
            .unwrap_or(&[]);
        let keys: Vec<VideoKey> = confirm
            .targets
            .iter()
            .map(|target| video_key(&target.item_id, &target.video_id))
            .collect();
        let (targets, bytes) = resolve_release_targets(entries, &keys);
        if targets.len() != confirm.targets.len() || bytes != confirm.bytes {
            if let Some(confirm) = self.storage.video_manager.confirm.as_mut() {
                confirm.targets = targets;
                confirm.bytes = bytes;
                confirm.confirm_focused = false;
                confirm.error = Some(crate::i18n::t("视频列表已变化，请重新确认").to_string());
            }
            cx.notify();
            return;
        }
        let request_id = crate::bg::next_recapture_request_id();
        self.storage.video_manager.pending_request_id = Some(request_id);
        self.storage.video_manager.error = None;
        if let Some(confirm) = self.storage.video_manager.confirm.as_mut() {
            confirm.request_id = request_id;
            confirm.busy = true;
            confirm.error = None;
        }
        self.bg.send(Job::ReleaseOfflineVideos {
            request_id,
            targets,
        });
        cx.notify();
    }

    /// 确认层按键统一处理（管理弹窗内与右键/内联菜单直删确认共用）。
    pub(crate) fn handle_video_release_confirm_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(confirm) = self.storage.video_manager.confirm.clone() else {
            return false;
        };
        let mods = ev.keystroke.modifiers;
        let raw_key = ev.keystroke.key.as_str();
        let key = if mods.shift && raw_key == "tab" {
            "shift-tab"
        } else {
            raw_key
        };
        let has_modifier = mods.control || mods.platform || mods.alt;
        match video_manager_confirm_key_action(key, ev.is_held, has_modifier, &confirm) {
            VideoManagerConfirmKeyAction::Ignore => {}
            VideoManagerConfirmKeyAction::Cancel => self.cancel_video_release_confirm(window, cx),
            VideoManagerConfirmKeyAction::ToggleFocus => {
                if let Some(confirm) = self.storage.video_manager.confirm.as_mut()
                    && !confirm.busy
                {
                    confirm.confirm_focused = !confirm.confirm_focused;
                }
                let focused_danger = self
                    .storage
                    .video_manager
                    .confirm
                    .as_ref()
                    .is_some_and(|confirm| confirm.confirm_focused);
                if focused_danger {
                    self.video_manager_danger_focus.focus(window, cx);
                } else {
                    self.video_manager_cancel_focus.focus(window, cx);
                }
            }
            VideoManagerConfirmKeyAction::Confirm => {
                self.execute_video_release_confirm(window, cx);
            }
        }
        cx.notify();
        true
    }

    /// 管理弹窗（含确认层）的按键统一入口：Esc 只退最顶层，Tab 留在层内，回车不误删。
    pub(crate) fn handle_video_manager_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mods = ev.keystroke.modifiers;
        let raw_key = ev.keystroke.key.as_str();
        let key = if mods.shift && raw_key == "tab" {
            "shift-tab"
        } else {
            raw_key
        };
        let has_modifier = mods.control || mods.platform || mods.alt;
        if self.storage.video_manager.confirm.is_some() {
            self.handle_video_release_confirm_key(ev, window, cx);
            return;
        }
        match video_manager_key_action(key, ev.is_held, has_modifier) {
            VideoManagerKeyAction::Ignore => {}
            VideoManagerKeyAction::CloseManager => self.close_video_manager(window, cx),
            VideoManagerKeyAction::CycleFocus => {
                let (selected_count, _) = self.video_manager_selected_stats();
                let can_cycle_primary =
                    selected_count > 0 && !self.storage.video_manager.release_pending();
                if can_cycle_primary && !self.video_manager_primary_focus.is_focused(window) {
                    self.video_manager_primary_focus.focus(window, cx);
                } else {
                    self.video_manager_focus.focus(window, cx);
                }
            }
        }
        cx.notify();
    }

    /// 消费后台释放结果：成功即时更新列表/设置页占用，失败给出清晰原因且可继续关闭重试。
    pub(crate) fn handle_video_release_done(
        &mut self,
        stamp: &str,
        request_id: u64,
        result: std::result::Result<VideoReleaseOutcome, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.storage.video_manager.pending_request_id != Some(request_id) {
            return;
        }
        self.storage.video_manager.pending_request_id = None;
        if self.current_library_stamp().as_deref() != Some(stamp) {
            self.storage.video_manager.confirm = None;
            cx.notify();
            return;
        }
        match result {
            Ok(outcome) => {
                let confirm_targets = self
                    .storage
                    .video_manager
                    .confirm
                    .as_ref()
                    .map(|confirm| confirm.targets.clone())
                    .unwrap_or_default();
                if outcome.released_count == 0 && outcome.failed > 0 {
                    let notice = release_success_notice(&outcome);
                    self.show_notice(notice.clone());
                    if let Some(confirm) = self.storage.video_manager.confirm.as_mut() {
                        confirm.busy = false;
                        confirm.confirm_focused = false;
                        confirm.error = Some(notice);
                    }
                    if self.storage.video_manager.open {
                        self.video_manager_cancel_focus.focus(window, cx);
                    }
                    cx.notify();
                    return;
                }
                let mut released = outcome.released_targets.clone();
                if released.is_empty()
                    && outcome.released_count > 0
                    && outcome.released_count >= confirm_targets.len()
                {
                    released = confirm_targets.clone();
                }
                self.storage.video_manager.confirm = None;
                self.storage.video_manager.error = None;
                let released_keys: BTreeSet<VideoKey> = released
                    .iter()
                    .map(|target| video_key(&target.item_id, &target.video_id))
                    .collect();
                self.storage
                    .video_manager
                    .selected
                    .retain(|key| !released_keys.contains(key));
                let entries = self
                    .storage_usage
                    .as_ref()
                    .map(|report| report.offline_videos.clone())
                    .unwrap_or_default();
                self.apply_released_videos_locally(&released, cx);
                if !released.is_empty() {
                    cloud_note_local_change!(self, cx);
                }
                let immediate = cx.reduce_motion() || !crate::motion::ui_motion_enabled();
                if !released.is_empty() && !immediate {
                    self.storage
                        .video_manager
                        .begin_removing(&entries, &released, Instant::now());
                } else if !released.is_empty() {
                    let now = Instant::now();
                    let rows: Vec<PendingVideoRemoval> = released
                        .iter()
                        .map(|target| {
                            let bytes = entries
                                .iter()
                                .find(|entry| {
                                    entry.item_id == target.item_id
                                        && entry.video_id == target.video_id
                                })
                                .map(|entry| entry.bytes)
                                .unwrap_or(0);
                            PendingVideoRemoval {
                                key: video_key(&target.item_id, &target.video_id),
                                target: target.clone(),
                                bytes,
                                started: now,
                            }
                        })
                        .collect();
                    self.remove_offline_entries_from_report(&rows);
                    self.force_request_storage_usage(cx);
                } else {
                    self.force_request_storage_usage(cx);
                }
                let notice = release_success_notice(&outcome);
                self.show_notice(notice.clone());
                if outcome.failed > 0 || outcome.skipped_ineligible > 0 {
                    self.notify_important(
                        "video-release-partial",
                        crate::i18n::t("部分离线视频未能释放"),
                        notice,
                        true,
                        None,
                    );
                }
                if self.storage.video_manager.open {
                    self.video_manager_focus.focus(window, cx);
                }
                self.refresh_stats();
                self.request_query(false);
                cx.notify();
            }
            Err(error) => {
                let notice = release_failure_notice(&error);
                self.show_notice(notice.clone());
                if let Some(confirm) = self.storage.video_manager.confirm.as_mut() {
                    confirm.busy = false;
                    confirm.confirm_focused = false;
                    confirm.error = Some(notice);
                }
                if self.storage.video_manager.open {
                    self.video_manager_cancel_focus.focus(window, cx);
                }
                cx.notify();
            }
        }
    }

    /// 确认层展示文案：标题/正文/主按钮均由锁定目标集合计算，保证与实际执行一致。
    pub(crate) fn video_manager_confirm_text(
        confirm: &VideoReleaseConfirm,
    ) -> (String, String, String) {
        let count = confirm.targets.len();
        (
            release_confirm_title(count, confirm.single_title.as_deref()),
            release_confirm_body(confirm.bytes),
            release_confirm_ok_label(count),
        )
    }

    /// 把应用后的新磁盘报告写入界面：清理过期选择，并重校验打开中的确认层范围。
    pub(crate) fn apply_video_manager_report(&mut self, report: DiskSpaceReport) {
        self.storage
            .video_manager
            .prune_selection(&report.offline_videos);
        if let Some(confirm) = self.storage.video_manager.confirm.as_ref()
            && !confirm.busy
        {
            let keys: Vec<VideoKey> = confirm
                .targets
                .iter()
                .map(|target| video_key(&target.item_id, &target.video_id))
                .collect();
            let (targets, bytes) = resolve_release_targets(&report.offline_videos, &keys);
            let changed = targets.len() != confirm.targets.len() || bytes != confirm.bytes;
            if changed {
                if targets.is_empty() {
                    self.storage.video_manager.confirm = None;
                    self.storage.video_manager.error =
                        Some(crate::i18n::t("视频列表已变化，请重新确认").to_string());
                } else if let Some(confirm) = self.storage.video_manager.confirm.as_mut() {
                    confirm.targets = targets;
                    confirm.bytes = bytes;
                    confirm.confirm_focused = false;
                    confirm.error = Some(crate::i18n::t("视频列表已变化，请重新确认").to_string());
                }
            }
        }
        self.storage_usage = Some(report);
    }

    /// 每帧推进离场动画并在结束时从报告缓存移除行、刷新真实磁盘占用。
    pub(crate) fn tick_video_manager_removals(
        &mut self,
        now: Instant,
        cx: &mut Context<Self>,
    ) -> bool {
        let immediate = cx.reduce_motion() || !crate::motion::ui_motion_enabled();
        let finished = self.storage.video_manager.step_removals(now, immediate);
        let mut active = self.storage.video_manager.has_removing();
        if !finished.is_empty() {
            self.remove_offline_entries_from_report(&finished);
            if let Some(report) = self.storage.video_manager.deferred_report.take() {
                self.apply_video_manager_report(report);
            }
            self.force_request_storage_usage(cx);
            active = self.storage.video_manager.has_removing();
        } else if !active && let Some(report) = self.storage.video_manager.deferred_report.take() {
            self.apply_video_manager_report(report);
        }
        active
    }

    fn remove_offline_entries_from_report(&mut self, removed: &[PendingVideoRemoval]) {
        let Some(report) = self.storage_usage.as_mut() else {
            return;
        };
        let mut freed = 0u64;
        for row in removed {
            report.offline_videos.retain(|entry| {
                !(entry.item_id == row.target.item_id && entry.video_id == row.target.video_id)
            });
            report.releasable_videos.retain(|video| {
                !(video.item_id == row.target.item_id && video.video_id == row.target.video_id)
            });
            freed = freed.saturating_add(row.bytes);
        }
        report.clipped_video_bytes = report.clipped_video_bytes.saturating_sub(freed);
        report.total_bytes = report.total_bytes.saturating_sub(freed);
    }

    /// 释放成功后同步本地已加载的文章/列表状态：只清本地文件与本地字节，保留内容身份、封面、正文与链接。
    fn apply_released_videos_locally(
        &mut self,
        released: &[VideoReleaseTarget],
        cx: &mut Context<Self>,
    ) {
        if released.is_empty() {
            return;
        }
        if let Some((active_item, active_video)) = self.video.active_video.clone()
            && released
                .iter()
                .any(|target| target.item_id == active_item && target.video_id == active_video)
        {
            if self.video.lightbox.is_some() {
                self.teardown_current_video_lightbox();
            }
            self.video.deactivate_video();
        }
        let mut first_ids: std::collections::HashMap<ItemId, String> =
            std::collections::HashMap::new();
        let mut touched_reader = false;
        if let Some(clip) = self.clip_reader.as_mut()
            && let Some(item) = clip.item.as_mut()
        {
            let targets: Vec<&str> = released
                .iter()
                .filter(|target| target.item_id == item.id)
                .map(|target| target.video_id.as_str())
                .collect();
            if !targets.is_empty() {
                let first_id = item
                    .effective_videos()
                    .into_iter()
                    .next()
                    .map(|video| video.id)
                    .unwrap_or_else(|| "v0".to_string());
                first_ids.insert(item.id.clone(), first_id);
                if !item.videos.is_empty() {
                    for video in item.videos.iter_mut() {
                        if targets.contains(&video.id.as_str()) {
                            // 只清本机文件与本地字节；content_sha256 / content_bytes 永不清空。
                            video.file = None;
                            video.bytes = 0;
                        }
                    }
                    let any_left = item.videos.iter().any(|video| {
                        video
                            .file
                            .as_deref()
                            .is_some_and(|file| !file.trim().is_empty())
                    });
                    if !any_left {
                        item.video_file = None;
                    }
                    if item.kind == ItemKind::Video {
                        item.bytes = item.videos.iter().map(|video| video.bytes).sum();
                    }
                } else if targets.iter().any(|vid| *vid == "v0") {
                    item.video_file = None;
                    if item.kind == ItemKind::Video {
                        item.bytes = 0;
                    }
                }
                let any_left = item.videos.iter().any(|video| {
                    video
                        .file
                        .as_deref()
                        .is_some_and(|file| !file.trim().is_empty())
                });
                if !any_left {
                    clip.video = Some(bg::ReaderVideoState {
                        ready: false,
                        file: None,
                    });
                }
                touched_reader = true;
            }
        }
        for target in released {
            let first = first_ids.get(&target.item_id).map(String::as_str);
            self.video
                .clear_deleted_done_slot(&target.item_id, &target.video_id, first);
        }
        if touched_reader {
            self.notify_reader_text_view(cx);
        }
        self.refresh_video_ui(cx);
    }
}
