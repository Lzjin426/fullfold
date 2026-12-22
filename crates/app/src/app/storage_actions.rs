//! 「设置 → 磁盘空间」交互动作：刷新统计、安全清理、释放本地视频与设置内清空回收站确认。

use crate::api::{
    DiskSpaceReport, ItemId, SafeCleanOutcome, TrashSnapshot, VideoReleaseOutcome,
    VideoReleaseTarget,
};
use crate::bg::{Job, Msg, TrashReview};
use crate::state::storage::{
    safe_clean_notice, storage_confirm_key_action, StorageConfirm, StorageConfirmKeyAction,
    StorageConfirmKind,
};
use crate::*;

impl AppView {
    /// 请求刷新真实磁盘占用（后台只读遍历，上限截断，不阻塞 UI、不写库）。
    pub(crate) fn request_storage_usage(&mut self, cx: &mut Context<Self>) {
        if self.storage_pending {
            return;
        }
        self.storage_pending = true;
        self.bg.send(Job::StorageUsage);
        cx.notify();
    }

    fn force_request_storage_usage(&mut self, cx: &mut Context<Self>) {
        self.storage_pending = false;
        self.request_storage_usage(cx);
    }

    pub(crate) fn toggle_storage_breakdown(&mut self, cx: &mut Context<Self>) {
        self.storage.breakdown_open = !self.storage.breakdown_open;
        cx.notify();
    }

    fn current_library_stamp(&self) -> Option<String> {
        self.lib.as_ref().map(crate::bg::library_stamp)
    }

    /// 一键安全清理（无需二次确认；按钮在后台请求在途时禁用）。
    pub(crate) fn request_storage_safe_clean(&mut self, cx: &mut Context<Self>) {
        if self.storage.clean_pending() {
            return;
        }
        let request_id = crate::bg::next_recapture_request_id();
        self.storage.clean_request_id = Some(request_id);
        self.bg.send(Job::StorageSafeClean { request_id });
        cx.notify();
    }

    /// 打开「释放本地视频」二次确认：锁定本次扫描出的可释放目标集合。
    pub(crate) fn open_storage_release_confirm(&mut self, cx: &mut Context<Self>) {
        let Some(report) = &self.storage_usage else {
            return;
        };
        if report.releasable_videos.is_empty() {
            self.show_notice(crate::i18n::t("没有可释放的网页剪藏离线视频").into());
            cx.notify();
            return;
        }
        let targets: Vec<VideoReleaseTarget> = report
            .releasable_videos
            .iter()
            .map(|video| VideoReleaseTarget {
                item_id: video.item_id.clone(),
                video_id: video.video_id.clone(),
            })
            .collect();
        let bytes = report.releasable_video_bytes();
        let request_id = crate::bg::next_recapture_request_id();
        self.storage.confirm = Some(StorageConfirm::release_videos(
            request_id, targets, bytes,
        ));
        cx.notify();
    }

    /// 打开设置内「清空回收站」危险二次确认：先取整库清单，确认后锁定集合锁内复核。
    pub(crate) fn open_storage_empty_trash_confirm(&mut self, cx: &mut Context<Self>) {
        let Some(stamp) = self.current_library_stamp() else {
            return;
        };
        let request_id = crate::bg::next_recapture_request_id();
        self.bg.send(Job::EmptyTrash {
            stamp: stamp.clone(),
            request_id,
            expected: None,
        });
        self.storage.confirm = Some(StorageConfirm::empty_trash(stamp, request_id));
        cx.notify();
    }

    pub(crate) fn cancel_storage_confirm(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let busy = self
            .storage
            .confirm
            .as_ref()
            .is_some_and(|confirm| confirm.busy);
        if busy {
            return;
        }
        self.storage.confirm = None;
        if self.window_controls.settings_tab.is_some() {
            self.grid_focus.focus(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn execute_storage_confirm(&mut self, cx: &mut Context<Self>) {
        let Some(confirm) = self.storage.confirm.as_ref() else {
            return;
        };
        if !confirm.can_confirm() {
            return;
        }
        match confirm.kind.clone() {
            StorageConfirmKind::ReleaseVideos {
                request_id,
                targets,
                ..
            } => {
                if let Some(confirm) = self.storage.confirm.as_mut() {
                    confirm.busy = true;
                    confirm.error = None;
                }
                self.bg.send(Job::StorageReleaseVideos { request_id, targets });
            }
            StorageConfirmKind::EmptyTrash {
                stamp,
                request_id,
                snapshot: Some(snapshot),
            } => {
                if self.current_library_stamp().as_deref() != Some(stamp.as_str()) {
                    if let Some(confirm) = self.storage.confirm.as_mut() {
                        confirm.error =
                            Some(crate::i18n::t("资料库已切换，请重新打开确认").into());
                        confirm.busy = false;
                    }
                    cx.notify();
                    return;
                }
                let ids: Vec<ItemId> = snapshot.keys().cloned().collect();
                self.video.clear_pending_if_in(&ids);
                if let Some(confirm) = self.storage.confirm.as_mut() {
                    confirm.busy = true;
                    confirm.error = None;
                }
                self.bg.send(Job::EmptyTrash {
                    stamp,
                    request_id,
                    expected: Some(snapshot),
                });
            }
            StorageConfirmKind::EmptyTrash { snapshot: None, .. } => return,
        }
        cx.notify();
    }

    /// 设置内二次确认键处理：拦截并吞掉所有按键；默认聚焦取消、回车不误删。
    pub(crate) fn handle_storage_confirm_key(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(confirm) = self.storage.confirm.as_ref() else {
            return false;
        };
        let mods = ev.keystroke.modifiers;
        let has_modifier = mods.shift || mods.control || mods.platform || mods.alt;
        let action = storage_confirm_key_action(
            ev.keystroke.key.as_str(),
            ev.is_held,
            has_modifier,
            confirm,
        );
        match action {
            StorageConfirmKeyAction::Ignore => {}
            StorageConfirmKeyAction::Cancel => self.cancel_storage_confirm(window, cx),
            StorageConfirmKeyAction::ToggleFocus => {
                if let Some(confirm) = self.storage.confirm.as_mut()
                    && !confirm.busy
                {
                    confirm.confirm_focused = !confirm.confirm_focused;
                }
                cx.notify();
            }
            StorageConfirmKeyAction::Confirm => self.execute_storage_confirm(cx),
        }
        true
    }

    /// 设置页「清空回收站」复用现有 `Job::EmptyTrash` 的锁内复核回包。
    /// 返回 true 表示已由设置内确认处理，不再走全局对话框逻辑。
    pub(crate) fn handle_storage_trash_review(
        &mut self,
        stamp: &str,
        request_id: u64,
        result: &std::result::Result<TrashReview, String>,
        cx: &mut Context<Self>,
    ) -> bool {
        let matches_confirm = self.storage.confirm.as_ref().is_some_and(|confirm| {
            matches!(
                &confirm.kind,
                StorageConfirmKind::EmptyTrash {
                    request_id: active,
                    ..
                } if *active == request_id
            )
        });
        if !matches_confirm {
            return false;
        }
        if let Some(confirm) = self.storage.confirm.as_mut() {
            confirm.confirm_focused = false;
            confirm.busy = false;
        }
        if self.current_library_stamp().as_deref() != Some(stamp) {
            self.storage.confirm = None;
            cx.notify();
            return true;
        }
        let Some(confirm) = self.storage.confirm.as_mut() else {
            return true;
        };
        match result {
            Ok(TrashReview::Deleted(done)) => {
                let deleted = done.deleted.clone();
                let failed = done.failed;
                let error = done.error.clone();
                self.storage.confirm = None;
                let Some(lib) = self.lib.as_ref().map(|lib| lib.root.clone()) else {
                    return true;
                };
                self.handle_empty_trash_done_outcome(lib, deleted, failed, error, cx);
                self.force_request_storage_usage(cx);
            }
            Ok(TrashReview::Review(next)) => {
                if let StorageConfirmKind::EmptyTrash { snapshot, .. } = &mut confirm.kind {
                    if snapshot.is_some() {
                        confirm.error = Some(crate::i18n::t("回收站已变化，请重新确认").into());
                    }
                    *snapshot = Some(std::sync::Arc::new(next.clone()));
                }
            }
            Err(error) => {
                if let StorageConfirmKind::EmptyTrash { snapshot, .. } = &mut confirm.kind {
                    *snapshot = None;
                    confirm.error = Some(error.clone());
                }
            }
        }
        cx.notify();
        true
    }

    /// 后台磁盘空间消息统一入口（扫描 / 安全清理 / 释放视频）。
    pub(crate) fn handle_storage_message(&mut self, msg: Msg, cx: &mut Context<Self>) {
        match msg {
            Msg::StorageUsage { stamp, result } => {
                self.storage_pending = false;
                if self.current_library_stamp().as_deref() == Some(stamp.as_str())
                    && let Ok(report) = result
                {
                    self.storage_usage = Some(report);
                }
                cx.notify();
            }
            Msg::StorageSafeCleanDone {
                stamp,
                request_id,
                result,
            } => {
                if self.storage.clean_request_id != Some(request_id) {
                    return;
                }
                self.storage.clean_request_id = None;
                if self.current_library_stamp().as_deref() != Some(stamp.as_str()) {
                    cx.notify();
                    return;
                }
                match result {
                    Ok(outcome) => {
                        self.show_notice(safe_clean_notice(&outcome));
                        if outcome.failed > 0 && outcome.error.is_some() {
                            self.notify_important(
                                "storage-clean-failed",
                                crate::i18n::t("部分缓存未能清理"),
                                safe_clean_notice(&outcome),
                                true,
                                None,
                            );
                        }
                        self.force_request_storage_usage(cx);
                    }
                    Err(error) => {
                        self.notify_important(
                            "storage-clean-failed",
                            crate::i18n::t("安全清理未完成"),
                            error,
                            true,
                            None,
                        );
                    }
                }
                cx.notify();
            }
            Msg::StorageReleaseDone {
                stamp,
                request_id,
                result,
            } => {
                let matches_confirm = self.storage.confirm.as_ref().is_some_and(|confirm| {
                    matches!(
                        &confirm.kind,
                        StorageConfirmKind::ReleaseVideos {
                            request_id: active,
                            ..
                        } if *active == request_id
                    )
                });
                if !matches_confirm {
                    return;
                }
                if self.current_library_stamp().as_deref() != Some(stamp.as_str()) {
                    self.storage.confirm = None;
                    cx.notify();
                    return;
                }
                match result {
                    Ok(outcome) => {
                        self.storage.confirm = None;
                        self.apply_video_release_outcome(outcome, cx);
                        self.force_request_storage_usage(cx);
                    }
                    Err(error) => {
                        if let Some(confirm) = self.storage.confirm.as_mut() {
                            confirm.busy = false;
                            confirm.error = Some(error);
                        }
                    }
                }
                cx.notify();
            }
            _ => {}
        }
    }

    fn apply_video_release_outcome(
        &mut self,
        outcome: VideoReleaseOutcome,
        cx: &mut Context<Self>,
    ) {
        let freed = crate::video_intake::bytes_label(outcome.released_bytes);
        if outcome.released_count > 0 && outcome.failed == 0 {
            self.show_notice(crate::i18n::tf(
                "已释放 {count} 个离线视频（{bytes}），条目、封面与正文已保留",
                &[
                    ("count", outcome.released_count.to_string()),
                    ("bytes", freed.clone()),
                ],
            ));
        } else if outcome.released_count > 0 && outcome.failed > 0 {
            self.notify_important(
                "video-release-partial",
                crate::i18n::t("部分离线视频未能释放"),
                crate::i18n::tf(
                    "已释放 {count} 个（{bytes}），{failed} 个未能删除：{error}",
                    &[
                        ("count", outcome.released_count.to_string()),
                        ("bytes", freed.clone()),
                        ("failed", outcome.failed.to_string()),
                        ("error", outcome.error.clone().unwrap_or_default()),
                    ],
                ),
                true,
                None,
            );
        } else if outcome.released_count == 0 && outcome.failed > 0 {
            self.notify_important(
                "video-release-failed",
                crate::i18n::t("释放本地视频失败"),
                outcome.error.clone().unwrap_or_else(|| {
                    crate::i18n::t("没有视频被删除，请稍后重试").to_string()
                }),
                true,
                None,
            );
        } else if outcome.skipped_ineligible > 0 {
            self.show_notice(
                crate::i18n::t("复核后没有可释放的网页剪藏离线视频").into(),
            );
        } else {
            self.show_notice(crate::i18n::t("没有可释放的离线视频").into());
        }
        if outcome.released_count > 0 {
            self.request_query(true);
            self.refresh_stats();
        }
        cx.notify();
    }

    /// 供测试/状态辅助：当前扫描报告。
    pub(crate) fn storage_report(&self) -> Option<&DiskSpaceReport> {
        self.storage_usage.as_ref()
    }

    /// 供测试/状态辅助：安全清理结果反馈（不触发后台）。
    pub(crate) fn storage_clean_outcome_notice(outcome: &SafeCleanOutcome) -> String {
        safe_clean_notice(outcome)
    }

    /// 供测试/状态辅助：锁定回收站确认快照。
    pub(crate) fn storage_confirm_snapshot(&self) -> Option<&TrashSnapshot> {
        match &self.storage.confirm.as_ref()?.kind {
            StorageConfirmKind::EmptyTrash {
                snapshot: Some(snapshot),
                ..
            } => Some(snapshot.as_ref()),
            _ => None,
        }
    }
}
