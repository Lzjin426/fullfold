//! Apple / iCloud 照片预览与视频按需拉取状态机（从 quiet.rs 拆出，控制单文件体量）。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use fullfold_core::apple_photos::{ApplePhotosView, PhotoPermission};

use super::quiet::{ApplePhotosState, APPLE_UNVERIFIED_EPOCH};

/// Apple / iCloud 照片高清预览拉取状态（按相册资产 localIdentifier 索引）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ApplePreviewPhase {
    /// 尚未请求。
    Idle,
    /// 正在本地缩略图之上按需拉取高清预览。
    Loading,
    /// 高清预览已落盘。
    Ready(PathBuf),
    /// 原件只在 iCloud 云端（离线或未下载）。
    CloudOnly,
    /// 其它失败。
    Failed(String),
}

/// Apple / iCloud 照片视频按需下载状态。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AppleVideoPhase {
    /// 正在按需下载原件（显示克制的圆形进度环）。
    Preparing,
    /// 已落盘可播放。
    Ready(PathBuf),
    /// 原件只在 iCloud 云端（离线或未下载）。
    CloudOnly,
    /// 其它失败。
    Failed(String),
}

/// 当前状态是否仍处于“内容未核验”遮挡态：权限未查、或内容未通过当前前台代际。
impl ApplePhotosState {
    pub(crate) fn content_unverified(&self, apple_active: bool, epoch: u64) -> bool {
        apple_active && (!self.permission_checked || self.checked_epoch != epoch)
    }

    /// 进入 / 切回 Apple 仓库时，只有当前代际已核验且仍可读才允许复用快照。
    pub(crate) fn entry_verified(&self, epoch: u64) -> bool {
        self.permission_checked && self.permission.can_read() && self.checked_epoch == epoch
    }

    /// 权限或范围可能变化时立即收回内容可见性，直到新一轮核验 / 扫描完成。
    pub(crate) fn invalidate_content_verification(&mut self) {
        self.checked_epoch = APPLE_UNVERIFIED_EPOCH;
        self.count_epoch = None;
    }

    /// 复查等待期间仅隐藏「正在检查…」这一行文字；遮挡判定本身不变。
    pub(crate) fn check_hint_delayed(&self) -> bool {
        self.recheck_hint_for.is_some() && !self.recheck_hint_visible
    }

    /// 为一次切回复查登记延迟提示；同一检查代次不重复排计时器。
    pub(crate) fn arm_recheck_hint(&mut self, epoch: u64, generation: u64) -> Option<u64> {
        let key = (epoch, generation);
        if self.recheck_hint_for == Some(key) {
            return None;
        }
        self.recheck_hint_token = self.recheck_hint_token.wrapping_add(1);
        self.recheck_hint_for = Some(key);
        self.recheck_hint_visible = false;
        Some(self.recheck_hint_token)
    }

    /// 延迟到时只更新提示呈现：激活代际、检查代次或令牌任一变化都丢弃。
    pub(crate) fn reveal_recheck_hint(
        &mut self,
        token: u64,
        epoch: u64,
        generation: u64,
        active_epoch: Option<u64>,
    ) -> bool {
        if self.recheck_hint_token != token
            || active_epoch != Some(epoch)
            || self.checking != Some((epoch, generation))
            || self.recheck_hint_for != Some((epoch, generation))
            || self.recheck_hint_visible
        {
            return false;
        }
        self.recheck_hint_visible = true;
        true
    }

    /// 核验完成 / 离开 / 新一轮检查开始：作废旧计时回调并恢复原有即时文案语义。
    pub(crate) fn reset_recheck_hint(&mut self) {
        self.recheck_hint_token = self.recheck_hint_token.wrapping_add(1);
        self.recheck_hint_for = None;
        self.recheck_hint_visible = false;
    }
}

impl Default for ApplePhotosState {
    fn default() -> Self {
        Self {
            permission: PhotoPermission::NotDetermined,
            permission_checked: false,
            auth_pending: false,
            recheck_on_activation: false,
            checked_epoch: 0,
            scan_epoch: 0,
            checking: None,
            recheck_hint_token: 0,
            recheck_hint_for: None,
            recheck_hint_visible: false,
            count_epoch: None,
            view: ApplePhotosView::All,
            active: false,
            previews: HashMap::new(),
            videos: HashMap::new(),
            preview_generation: 0,
            preview_cancel: None,
            preview_active_local_id: None,
            video_generation: 0,
            video_cancel: None,
            video_active_local_id: None,
        }
    }
}

impl ApplePhotosState {
    /// 发起新的高清预览请求：取消旧任务并推进代际，返回 `(代际, 取消开关)`。
    pub(crate) fn begin_preview_request(&mut self) -> (u64, Arc<AtomicBool>) {
        if let Some(cancel) = self.preview_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.preview_generation = self.preview_generation.wrapping_add(1);
        let cancel = Arc::new(AtomicBool::new(false));
        self.preview_cancel = Some(cancel.clone());
        (self.preview_generation, cancel)
    }

    /// 取消预览高清请求（切图 / 关预览 / 切仓库）：旧结果到达时按代际丢弃。
    pub(crate) fn cancel_preview_requests(&mut self) {
        if let Some(cancel) = self.preview_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.preview_generation = self.preview_generation.wrapping_add(1);
        self.preview_active_local_id = None;
        for phase in self.previews.values_mut() {
            if matches!(phase, ApplePreviewPhase::Loading) {
                *phase = ApplePreviewPhase::Idle;
            }
        }
    }

    pub(crate) fn preview_result_current(&self, generation: u64) -> bool {
        generation == self.preview_generation
    }

    /// 落地高清预览结果；代际过期或已取消返回 `false`（调用方静默丢弃）。
    pub(crate) fn apply_preview_result(
        &mut self,
        local_id: String,
        generation: u64,
        result: crate::bg::AppleFetchOutcome,
    ) -> bool {
        if !self.preview_result_current(generation) {
            return false;
        }
        let phase = match result {
            crate::bg::AppleFetchOutcome::Ready(path) => ApplePreviewPhase::Ready(path),
            crate::bg::AppleFetchOutcome::CloudOnly => ApplePreviewPhase::CloudOnly,
            crate::bg::AppleFetchOutcome::Failed(message) => ApplePreviewPhase::Failed(message),
        };
        self.previews.insert(local_id, phase);
        true
    }

    /// 发起新的 Apple 视频按需下载：取消旧任务并推进代际。
    pub(crate) fn begin_video_request(&mut self) -> (u64, Arc<AtomicBool>) {
        if let Some(cancel) = self.video_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.video_generation = self.video_generation.wrapping_add(1);
        let cancel = Arc::new(AtomicBool::new(false));
        self.video_cancel = Some(cancel.clone());
        (self.video_generation, cancel)
    }

    /// 取消视频按需下载（切图 / 关预览 / 切仓库 / 重试）；清掉 Preparing 占位允许重试。
    pub(crate) fn cancel_video_request(&mut self) {
        if let Some(cancel) = self.video_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.video_generation = self.video_generation.wrapping_add(1);
        self.video_active_local_id = None;
        self.videos
            .retain(|_, phase| !matches!(phase, AppleVideoPhase::Preparing));
    }

    pub(crate) fn video_result_current(&self, generation: u64) -> bool {
        generation == self.video_generation
    }

    /// 落地视频准备结果；代际过期返回 `false`（调用方静默丢弃）。
    pub(crate) fn apply_video_result(
        &mut self,
        local_id: String,
        generation: u64,
        result: crate::bg::AppleFetchOutcome,
    ) -> bool {
        if !self.video_result_current(generation) {
            return false;
        }
        let phase = match result {
            crate::bg::AppleFetchOutcome::Ready(path) => AppleVideoPhase::Ready(path),
            crate::bg::AppleFetchOutcome::CloudOnly => AppleVideoPhase::CloudOnly,
            crate::bg::AppleFetchOutcome::Failed(message) => AppleVideoPhase::Failed(message),
        };
        self.videos.insert(local_id, phase);
        true
    }
}
