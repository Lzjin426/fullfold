//! Apple / iCloud 照片预览与视频按需拉取状态机（从 quiet.rs 拆出，控制单文件体量）。

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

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
    /// 请求被系统/PhotoKit 取消：已清在途，不自动重发，显式重试开启新一代。
    Canceled,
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
            permission: fullfold_core::apple_photos::PhotoPermission::NotDetermined,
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
            view: fullfold_core::apple_photos::ApplePhotosView::All,
            active: false,
            previews: std::collections::HashMap::new(),
            videos: std::collections::HashMap::new(),
            preview_generation: 0,
            preview_cancel: None,
            preview_active_local_id: None,
            preview_request_local_id: None,
            preview_backfill_local_id: None,
            auto: Default::default(),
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
        self.preview_request_local_id = None;
        self.preview_backfill_local_id = None;
        let cancel = Arc::new(AtomicBool::new(false));
        self.preview_cancel = Some(cancel.clone());
        (self.preview_generation, cancel)
    }

    /// 发起指定资产的高清预览请求：代际与该资产绑定，旧回包不可能串到别的照片。
    #[cfg(test)]
    pub(crate) fn begin_preview_request_for(&mut self, local_id: &str) -> (u64, Arc<AtomicBool>) {
        self.begin_preview_request_for_entry(local_id, false)
    }

    /// 发起预览请求并登记成功后是否仅回填缺失的小尺寸缩略图（云朵 / 重试显式入口）。
    pub(crate) fn begin_preview_request_for_entry(
        &mut self,
        local_id: &str,
        backfill: bool,
    ) -> (u64, Arc<AtomicBool>) {
        let request = self.begin_preview_request();
        self.preview_request_local_id = Some(local_id.to_string());
        self.preview_backfill_local_id = backfill.then(|| local_id.to_string());
        request
    }

    /// 命中同一资产已有在途请求时，升级登记成功后回填缺失小图。
    pub(crate) fn arm_preview_backfill(&mut self, local_id: &str) {
        self.preview_backfill_local_id = Some(local_id.to_string());
    }

    /// 取出当前预览代次是否登记了回填；只匹配当前资产，过期结果不会误触发。
    pub(crate) fn take_preview_backfill(&mut self, local_id: &str) -> bool {
        if self.preview_backfill_local_id.as_deref() == Some(local_id) {
            self.preview_backfill_local_id = None;
            true
        } else {
            false
        }
    }

    /// 取消预览高清请求（切图 / 关预览 / 切仓库）：旧结果到达时按代际与资产丢弃。
    pub(crate) fn cancel_preview_requests(&mut self) {
        if let Some(cancel) = self.preview_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.preview_generation = self.preview_generation.wrapping_add(1);
        self.preview_request_local_id = None;
        self.preview_backfill_local_id = None;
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

    /// 落地高清预览结果；代际/资产不匹配或已取消返回 `false`（调用方静默丢弃）。
    pub(crate) fn apply_preview_result(
        &mut self,
        local_id: String,
        generation: u64,
        result: crate::bg::AppleFetchOutcome,
    ) -> bool {
        if !self.preview_result_current(generation) {
            return false;
        }
        if let Some(expected) = self.preview_request_local_id.as_deref()
            && expected != local_id
        {
            return false;
        }
        if matches!(result, crate::bg::AppleFetchOutcome::Canceled) {
            // 系统取消：清掉在途代次与取消句柄，不自动重发；显式重试会开启新一代。
            if let Some(cancel) = self.preview_cancel.take() {
                cancel.store(true, Ordering::Relaxed);
            }
            self.previews.insert(local_id, ApplePreviewPhase::Canceled);
            self.preview_request_local_id = None;
            self.preview_backfill_local_id = None;
            self.preview_generation = self.preview_generation.wrapping_add(1);
            return true;
        }
        let phase = match result {
            crate::bg::AppleFetchOutcome::Ready(path) => ApplePreviewPhase::Ready(path),
            crate::bg::AppleFetchOutcome::CloudOnly => ApplePreviewPhase::CloudOnly,
            crate::bg::AppleFetchOutcome::Failed(message) => ApplePreviewPhase::Failed(message),
            crate::bg::AppleFetchOutcome::Canceled => unreachable!(),
        };
        self.previews.insert(local_id, phase);
        true
    }

    /// 换库重置：取消旧库任务并保留已推进的代次，避免旧库迟到回包撞上新库重置后的代次。
    pub(crate) fn reset_for_library(&mut self) {
        self.cancel_preview_requests();
        self.cancel_video_request();
        self.cancel_auto_requests();
        let preview_generation = self.preview_generation;
        let video_generation = self.video_generation;
        self.auto.reset_for_library();
        let auto = std::mem::take(&mut self.auto);
        *self = Self {
            preview_generation,
            video_generation,
            auto,
            ..Self::default()
        };
    }

    /// 当前上下文不允许落地预览结果时，只清同代同资产的 Loading 占位，不写入也不回填结果。
    pub(crate) fn drop_preview_result(&mut self, local_id: &str, generation: u64) {
        if !self.preview_result_current(generation) {
            return;
        }
        if self
            .preview_request_local_id
            .as_deref()
            .is_some_and(|expected| expected != local_id)
        {
            return;
        }
        if matches!(self.previews.get(local_id), Some(ApplePreviewPhase::Loading)) {
            self.previews
                .insert(local_id.to_string(), ApplePreviewPhase::Idle);
        }
        self.preview_request_local_id = None;
        self.preview_backfill_local_id = None;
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
            crate::bg::AppleFetchOutcome::Canceled => {
                AppleVideoPhase::Failed(crate::i18n::t("加载已取消").to_string())
            }
        };
        self.videos.insert(local_id, phase);
        true
    }
}
