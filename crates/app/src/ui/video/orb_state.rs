//! 右下角 38px 磨砂安静进度小球 & 跨页完成轻提示的纯状态机（与渲染解耦，可完整单测）。
//!
//! 严格遵循 Fullfold 安静克制铁律：
//! - 零飞粒子、零脉冲光圈、零过冲弹跳；
//! - 下载中显示细腻单色进度环与百分比，悬停/点击展开 274px 极简浮卡；
//! - 全部完成后静静变为绿色打勾 `✓`，停留 3.2s（悬停暂停）后柔和淡出并自动清场；
//! - 跨页完成时在右上角轻弹一条素雅提示条，支持一键「直达播放」。

use std::time::Duration;
use web_time::Instant;

use crate::api::ItemId;

/// 全部任务完成后 `✓` 停留时长（毫秒），与拍板 v4 样例严格对齐。
pub(crate) const ORB_DONE_HOLD_MS: u64 = 3200;
/// 全部完成后淡出时长（毫秒）。
pub(crate) const ORB_DONE_FADE_MS: u64 = 240;
/// 鼠标离开小球/浮卡后的收起防抖（毫秒），允许指针顺滑移动。
pub(crate) const ORB_LEAVE_DEBOUNCE_MS: u64 = 160;
/// 跨页完成轻提示停留时长（毫秒）。
pub(crate) const COMPLETE_TOAST_TTL_MS: u64 = 4500;

/// 单条下载任务在小球明细浮卡中的状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DownloadOrbTaskStatus {
    Resolving,
    Downloading,
    Finalizing,
    Done,
    Failed(String),
}

/// 进度小球中展示的一条视频下载任务快照。
#[derive(Clone, Debug)]
pub(crate) struct DownloadOrbTask {
    pub item_id: ItemId,
    pub video_id: String,
    pub title: String,
    pub is_first_video: bool,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub speed_bps: Option<u64>,
    /// 仅由真实 `downloaded / total` 推导；总量未知时恒为 `None`，绝不合成假百分比。
    pub percent: Option<u8>,
    pub status: DownloadOrbTaskStatus,
    pub updated_at: Instant,
}

impl DownloadOrbTask {
    pub(crate) fn is_active(&self) -> bool {
        matches!(
            self.status,
            DownloadOrbTaskStatus::Resolving
                | DownloadOrbTaskStatus::Downloading
                | DownloadOrbTaskStatus::Finalizing
        )
    }

    pub(crate) fn is_failed(&self) -> bool {
        matches!(self.status, DownloadOrbTaskStatus::Failed(_))
    }

    pub(crate) fn matches_slot(&self, item_id: &str, video_id: &str) -> bool {
        self.item_id == item_id && self.video_id == video_id
    }
}

/// 跨页浏览期间下载完成时的右上角素雅轻提示。
#[derive(Clone, Debug)]
pub(crate) struct QuietCompleteToast {
    pub item_id: ItemId,
    pub video_id: String,
    pub title: String,
    pub shown_at: Instant,
    pub expires_at: Option<Instant>,
    remaining: Duration,
}

impl QuietCompleteToast {
    pub(crate) fn new(item_id: ItemId, video_id: String, title: String, now: Instant) -> Self {
        let ttl = Duration::from_millis(COMPLETE_TOAST_TTL_MS);
        Self {
            item_id,
            video_id,
            title,
            shown_at: now,
            expires_at: Some(now + ttl),
            remaining: ttl,
        }
    }

    pub(crate) fn set_hovered(&mut self, hovered: bool, now: Instant) {
        if hovered {
            if let Some(at) = self.expires_at.take() {
                self.remaining = at.saturating_duration_since(now);
            }
        } else if self.expires_at.is_none() {
            self.expires_at = Some(now + self.remaining);
        }
    }

    pub(crate) fn is_expired(&self, now: Instant) -> bool {
        self.expires_at.is_some_and(|at| now >= at)
    }

    pub(crate) fn alpha(&self, now: Instant) -> f32 {
        let enter = (now.saturating_duration_since(self.shown_at).as_secs_f32() / 0.19).clamp(0.0, 1.0);
        let leave = self
            .expires_at
            .map(|at| (at.saturating_duration_since(now).as_secs_f32() / 0.18).clamp(0.0, 1.0))
            .unwrap_or(1.0);
        enter.min(leave)
    }
}

/// 右下角 38px 磨砂小球的当前视觉态。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum OrbVisualPhase {
    Hidden,
    Active {
        /// 仅统计总量已知任务的真实平均值；全部未知时为 `None`（收起球只显示状态图标）。
        avg_percent: Option<u8>,
        done_count: usize,
        total_count: usize,
    },
    Error {
        failed_count: usize,
        total_count: usize,
    },
    AllDone {
        total_count: usize,
        alpha: f32,
    },
}

/// 应用级视频下载小球（收起态）与 318px 展开任务卡状态机。
#[derive(Default)]
pub(crate) struct DownloadOrbState {
    pub tasks: Vec<DownloadOrbTask>,
    pub hovered: bool,
    pub pinned_open: bool,
    /// 318px 任务卡展开态：新任务/失败/当前文章完成时自动展开；点 X 收起回小球，下载不中断。
    pub card_open: bool,
    leave_deadline: Option<Instant>,
    all_done_at: Option<Instant>,
    pub complete_toast: Option<QuietCompleteToast>,
    /// 行内「取消下载」二次确认目标 `(item_id, video_id)`，防止误点直接中断。
    pub confirming_cancel: Option<(ItemId, String)>,
}

impl DownloadOrbState {
    pub(crate) fn clear(&mut self) {
        self.tasks.clear();
        self.hovered = false;
        self.pinned_open = false;
        self.card_open = false;
        self.leave_deadline = None;
        self.all_done_at = None;
        self.complete_toast = None;
        self.confirming_cancel = None;
    }

    /// 展开 318px 任务卡（有任务时才生效）。
    pub(crate) fn show_card(&mut self) {
        if !self.tasks.is_empty() {
            self.card_open = true;
            self.leave_deadline = None;
        }
    }

    /// 收起任务卡回到静默进度小球；不取消任何下载。全部任务已完成时顺手清场。
    pub(crate) fn dismiss_card(&mut self) {
        self.card_open = false;
        self.hovered = false;
        self.pinned_open = false;
        self.leave_deadline = None;
        self.confirming_cancel = None;
        if !self
            .tasks
            .iter()
            .any(|t| t.is_active() || t.is_failed())
        {
            self.tasks.clear();
            self.all_done_at = None;
        }
    }

    /// 某条目下与指定槽位匹配的任务快照（首条视频兼容空槽键）。
    pub(crate) fn task_for(
        &self,
        item_id: &str,
        video_id: &str,
        is_first_video: bool,
    ) -> Option<&DownloadOrbTask> {
        self.tasks.iter().find(|t| {
            t.item_id == item_id
                && (t.video_id == video_id || (is_first_video && t.video_id.is_empty()))
        })
    }

    pub(crate) fn is_confirming_cancel(&self, item_id: &str, video_id: &str) -> bool {
        self.confirming_cancel
            .as_ref()
            .is_some_and(|(iid, vid)| iid == item_id && vid == video_id)
    }

    /// 登记一条新发起的视频下载任务（若同槽位已存在则原地重置为解析态）。
    pub(crate) fn start_task(
        &mut self,
        item_id: ItemId,
        video_id: String,
        title: String,
        is_first_video: bool,
        total: Option<u64>,
        now: Instant,
    ) {
        // 如果此前所有旧任务已经完成，新批次开启前清理已完成的历史条，避免浮卡冗长。
        if !self.tasks.iter().any(DownloadOrbTask::is_active)
            && !self.tasks.iter().any(DownloadOrbTask::is_failed)
        {
            self.tasks.clear();
        }
        self.all_done_at = None;
        if let Some(existing) = self
            .tasks
            .iter_mut()
            .find(|t| t.matches_slot(&item_id, &video_id))
        {
            existing.title = title;
            existing.is_first_video = is_first_video;
            existing.downloaded = 0;
            existing.total = total;
            existing.speed_bps = None;
            existing.percent = None;
            existing.status = DownloadOrbTaskStatus::Resolving;
            existing.updated_at = now;
            return;
        }
        self.tasks.push(DownloadOrbTask {
            item_id,
            video_id,
            title,
            is_first_video,
            downloaded: 0,
            total,
            speed_bps: None,
            percent: None,
            status: DownloadOrbTaskStatus::Resolving,
            updated_at: now,
        });
    }

    /// 更新正在下载任务的进度与速度。
    pub(crate) fn update_progress(
        &mut self,
        item_id: &str,
        video_id: &str,
        phase: &'static str,
        downloaded: u64,
        total: Option<u64>,
        speed_bps: Option<u64>,
        now: Instant,
    ) {
        let Some(task) = self
            .tasks
            .iter_mut()
            .find(|t| t.matches_slot(item_id, video_id))
        else {
            return;
        };
        task.downloaded = downloaded;
        task.total = total.or(task.total);
        if speed_bps.is_some() || phase != "download" {
            task.speed_bps = speed_bps;
        }
        task.status = match phase {
            "resolve" => DownloadOrbTaskStatus::Resolving,
            "finalize" => DownloadOrbTaskStatus::Finalizing,
            _ => DownloadOrbTaskStatus::Downloading,
        };
        let real = crate::ui::video::labels::real_percent(downloaded, task.total)
            .map(|pct| pct.min(99) as u8);
        task.percent = match task.status {
            DownloadOrbTaskStatus::Resolving
            | DownloadOrbTaskStatus::Downloading
            | DownloadOrbTaskStatus::Finalizing => real,
            DownloadOrbTaskStatus::Done => Some(100),
            DownloadOrbTaskStatus::Failed(_) => task.percent,
        };
        task.updated_at = now;
    }

    /// 标记指定任务完成；若全部任务均已完成且无失败则进入 3.2s 安静打勾倒计时。
    pub(crate) fn mark_done(
        &mut self,
        item_id: &str,
        video_id: &str,
        actual_video_id: &str,
        bytes: u64,
        notify_cross_page: bool,
        now: Instant,
    ) {
        let mut completed_title: Option<String> = None;
        if let Some(task) = self
            .tasks
            .iter_mut()
            .find(|t| t.matches_slot(item_id, video_id) || t.matches_slot(item_id, actual_video_id))
        {
            if !actual_video_id.is_empty() {
                task.video_id = actual_video_id.to_string();
            }
            task.downloaded = bytes.max(task.downloaded);
            task.total = Some(bytes.max(task.total.unwrap_or(bytes)));
            task.speed_bps = None;
            task.percent = Some(100);
            task.status = DownloadOrbTaskStatus::Done;
            task.updated_at = now;
            completed_title = Some(task.title.clone());
        }
        if notify_cross_page && let Some(title) = completed_title {
            self.complete_toast = Some(QuietCompleteToast::new(
                item_id.to_string(),
                actual_video_id.to_string(),
                title,
                now,
            ));
        }
        if self.is_confirming_cancel(item_id, video_id)
            || self.is_confirming_cancel(item_id, actual_video_id)
        {
            self.confirming_cancel = None;
        }
        self.refresh_all_done_timer(now);
    }

    /// 标记指定任务失败（停在可重试态，不自动淡出）。
    pub(crate) fn mark_failed(&mut self, item_id: &str, video_id: &str, reason: String, now: Instant) {
        if let Some(task) = self
            .tasks
            .iter_mut()
            .find(|t| t.matches_slot(item_id, video_id))
        {
            task.speed_bps = None;
            task.status = DownloadOrbTaskStatus::Failed(reason);
            task.updated_at = now;
        }
        if self.is_confirming_cancel(item_id, video_id) {
            self.confirming_cancel = None;
        }
        self.all_done_at = None;
    }

    /// 用户取消或删除条目时移除任务行。
    pub(crate) fn remove_slot(&mut self, item_id: &str, video_id: &str, now: Instant) {
        if self.is_confirming_cancel(item_id, video_id) {
            self.confirming_cancel = None;
        }
        self.tasks.retain(|t| !t.matches_slot(item_id, video_id));
        if self.tasks.is_empty() {
            self.pinned_open = false;
            self.card_open = false;
            self.all_done_at = None;
        } else {
            self.refresh_all_done_timer(now);
        }
    }

    /// 移除指定条目集合下的全部任务（删进回收站 / 彻底删除）。
    pub(crate) fn remove_items(&mut self, ids: &[ItemId], now: Instant) {
        if self
            .confirming_cancel
            .as_ref()
            .is_some_and(|(iid, _)| ids.contains(iid))
        {
            self.confirming_cancel = None;
        }
        self.tasks.retain(|t| !ids.contains(&t.item_id));
        if self
            .complete_toast
            .as_ref()
            .is_some_and(|toast| ids.contains(&toast.item_id))
        {
            self.complete_toast = None;
        }
        if self.tasks.is_empty() {
            self.pinned_open = false;
            self.card_open = false;
            self.all_done_at = None;
        } else {
            self.refresh_all_done_timer(now);
        }
    }

    fn refresh_all_done_timer(&mut self, now: Instant) {
        if self.tasks.is_empty() {
            self.all_done_at = None;
            return;
        }
        let any_active = self.tasks.iter().any(DownloadOrbTask::is_active);
        let any_failed = self.tasks.iter().any(DownloadOrbTask::is_failed);
        if !any_active && !any_failed {
            self.all_done_at = Some(now);
        } else {
            self.all_done_at = None;
        }
    }

    pub(crate) fn set_hovered(&mut self, hovered: bool, now: Instant) {
        if hovered {
            self.hovered = true;
            self.leave_deadline = None;
            // 悬停期间暂停完成淡出计时，指针离开后再从头温和淡出。
            if self.all_done_at.is_some() {
                self.all_done_at = Some(now);
            }
        } else {
            self.leave_deadline = Some(now + Duration::from_millis(ORB_LEAVE_DEBOUNCE_MS));
        }
    }

    pub(crate) fn toggle_pinned(&mut self) {
        if !self.tasks.is_empty() {
            self.pinned_open = !self.pinned_open;
        }
    }

    pub(crate) fn close_popover(&mut self) {
        self.pinned_open = false;
        self.card_open = false;
        self.hovered = false;
        self.leave_deadline = None;
        self.confirming_cancel = None;
    }

    pub(crate) fn popover_open(&self) -> bool {
        !self.tasks.is_empty() && (self.hovered || self.pinned_open || self.card_open)
    }

    pub(crate) fn active_count(&self) -> usize {
        self.tasks.iter().filter(|t| t.is_active()).count()
    }

    pub(crate) fn visual_phase(&self, now: Instant) -> OrbVisualPhase {
        let total = self.tasks.len();
        if total == 0 {
            return OrbVisualPhase::Hidden;
        }
        let active = self.active_count();
        let failed = self.tasks.iter().filter(|t| t.is_failed()).count();
        if active > 0 {
            // 只统计活跃与已完成任务的真实进度：未知总量任务与已失败任务的旧进度都不参与平均。
            let known: Vec<u8> = self
                .tasks
                .iter()
                .filter(|t| t.is_active() || matches!(t.status, DownloadOrbTaskStatus::Done))
                .filter_map(|t| t.percent)
                .collect();
            let avg = (!known.is_empty()).then(|| {
                (known.iter().map(|p| *p as u32).sum::<u32>() / known.len() as u32).min(100) as u8
            });
            return OrbVisualPhase::Active {
                avg_percent: avg,
                done_count: total.saturating_sub(active + failed),
                total_count: total,
            };
        }
        if failed > 0 {
            return OrbVisualPhase::Error {
                failed_count: failed,
                total_count: total,
            };
        }
        let alpha = if self.hovered || self.pinned_open || self.card_open {
            1.0
        } else if let Some(done_at) = self.all_done_at {
            let elapsed_ms = now.saturating_duration_since(done_at).as_millis() as u64;
            if elapsed_ms <= ORB_DONE_HOLD_MS {
                1.0
            } else {
                let fade = (elapsed_ms - ORB_DONE_HOLD_MS) as f32 / ORB_DONE_FADE_MS as f32;
                (1.0 - fade).clamp(0.0, 1.0)
            }
        } else {
            1.0
        };
        if alpha <= 0.001 {
            OrbVisualPhase::Hidden
        } else {
            OrbVisualPhase::AllDone {
                total_count: total,
                alpha,
            }
        }
    }

    /// 帧时钟推进：处理离开防抖、全部完成后的自动淡出清场、以及跨页轻提示过期。
    /// 返回 `true` 表示仍有渐隐/倒计时需要下一帧，静止后自动停帧不空转。
    pub(crate) fn tick(&mut self, now: Instant) -> bool {
        let mut need_frame = false;

        if let Some(deadline) = self.leave_deadline {
            if now >= deadline {
                self.leave_deadline = None;
                self.hovered = false;
                if self.all_done_at.is_some() {
                    self.all_done_at = Some(now);
                }
            } else {
                need_frame = true;
            }
        }

        if let Some(done_at) = self.all_done_at {
            if self.hovered || self.pinned_open || self.card_open {
                self.all_done_at = Some(now);
            } else {
                let total_wait = ORB_DONE_HOLD_MS + ORB_DONE_FADE_MS;
                let elapsed = now.saturating_duration_since(done_at).as_millis() as u64;
                if elapsed >= total_wait {
                    self.tasks.clear();
                    self.all_done_at = None;
                    self.pinned_open = false;
                    self.card_open = false;
                } else {
                    need_frame = true;
                }
            }
        }

        if let Some(toast) = &self.complete_toast {
            if toast.is_expired(now) {
                self.complete_toast = None;
            } else if toast.expires_at.is_some() {
                need_frame = true;
            } else if now.saturating_duration_since(toast.shown_at) < Duration::from_millis(200) {
                need_frame = true;
            }
        }

        need_frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn close_popover_keeps_active_download_task_running() {
        let now = Instant::now();
        let mut orb = DownloadOrbState::default();
        orb.start_task("item_1".into(), "vid_1".into(), "demo".into(), true, Some(1000), now);
        orb.update_progress("item_1", "vid_1", "download", 420, Some(1000), Some(100), now);
        orb.toggle_pinned();
        assert!(orb.popover_open());
        orb.confirming_cancel = Some(("item_1".into(), "vid_1".into()));
        assert!(orb.is_confirming_cancel("item_1", "vid_1"));
        orb.close_popover();
        assert!(!orb.popover_open());
        assert_eq!(orb.active_count(), 1);
        assert!(orb.confirming_cancel.is_none());
        assert_eq!(orb.tasks.len(), 1);
        assert!(orb.tasks[0].is_active());
        assert!(matches!(
            orb.visual_phase(now),
            OrbVisualPhase::Active { avg_percent: Some(42), done_count: 0, total_count: 1 }
        ));
    }
}
