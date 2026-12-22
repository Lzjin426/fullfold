//! iCloud 照片预览与视频按需拉取状态机（从 quiet.rs 拆出，控制单文件体量）。

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::quiet::{AppleCheckAction, ApplePhotosState, APPLE_UNVERIFIED_EPOCH};

/// Apple 预览白名单索引：按当前可见清单 revision 惰性重建的 O(1) 查表结构，
/// 切换库 / Repo / 筛选后随 `flat_revision` 失效，避免每帧线性扫描上万项。
#[derive(Default)]
pub(crate) struct AppleAllowedIndex {
    revision: Option<u64>,
    flat_ptr: usize,
    flat_len: usize,
    ids: HashSet<String>,
    #[cfg(test)]
    pub(crate) rebuilds: usize,
}

impl AppleAllowedIndex {
    pub(crate) fn refresh(&mut self, revision: u64, flat: &[fullfold_core::quiet_gallery::QuietImage]) {
        let ptr = flat.as_ptr() as usize;
        let len = flat.len();
        if self.revision == Some(revision) && self.flat_ptr == ptr && self.flat_len == len {
            return;
        }
        self.revision = Some(revision);
        self.flat_ptr = ptr;
        self.flat_len = len;
        #[cfg(test)]
        {
            self.rebuilds += 1;
        }
        self.ids.clear();
        for image in flat {
            if image.is_apple_photo() && !image.is_video {
                self.ids.insert(image.source_id.clone());
            }
        }
    }

    pub(crate) fn contains(&self, local_id: &str) -> bool {
        self.ids.contains(local_id)
    }
}

/// iCloud 照片高清预览拉取状态（按相册资产 localIdentifier 索引）。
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

/// iCloud 照片视频按需下载状态。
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

/// 纯决策：只有已证明权限与内容未变时才允许接管/展示；否则一律清空重扫。
///
/// 首扫尚未有已就绪画面（`has_gallery == false`）时没有可证明“内容未变”的基线，
/// 即使权限枚举未变也不得接管前一代扫描，必须重新扫描。
pub(crate) fn apple_check_action(
    unchanged: bool,
    permission: fullfold_core::apple_photos::PhotoPermission,
    scan_running: bool,
    has_gallery: bool,
) -> AppleCheckAction {
    if !unchanged || !permission.can_read() {
        return AppleCheckAction::Settle;
    }
    match (scan_running, has_gallery) {
        (true, false) => AppleCheckAction::Settle,
        (true, true) if permission.is_limited() => AppleCheckAction::CancelScanAndReveal,
        (true, true) => AppleCheckAction::AdoptRunningScan,
        (false, false) => AppleCheckAction::ResumeScan,
        (false, true) => AppleCheckAction::RevealOnly,
    }
}

/// 静默复核被后台拥塞拒绝后的受控退避状态：展示层继续保留旧网格，
/// 严格动作闸门保持拦截，并按指数退避补查权限变化 / 撤权。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct AppleRecheckRetry {
    /// 连续拥塞次数（成功核验或内容作废时清零）。
    pub(crate) attempts: u8,
    /// 计时器令牌：每次预约 / 清零递增，旧计时回调据此丢弃。
    pub(crate) token: u64,
    /// 是否有一次复核待补查（严格动作闸门据此保持拦截）。
    pub(crate) pending: bool,
}

/// 当前状态是否仍处于“内容未核验”遮挡态：权限未查、或内容未通过当前前台代际。
impl ApplePhotosState {
    /// 统一处理单张 Apple 高清预览的缓存校验与重建决策：
    /// 内存 `Ready` 与磁盘缓存都先按原图分辨率校验（低清/损坏自动删除并继续重建）；
    /// 达标复用；未命中则在通过状态门后登记新代次与 `Loading` 并返回待发送任务。
    pub(crate) fn request_or_reuse_preview(
        &mut self,
        local_id: &str,
        dest: &std::path::Path,
        width: u32,
        height: u32,
        allow_retry: bool,
        backfill_small: bool,
    ) -> ApplePreviewRequestAction {
        if self.preview_active_local_id.as_deref() != Some(local_id) {
            self.cancel_preview_requests();
            self.preview_active_local_id = Some(local_id.to_string());
        }
        if let Some(ApplePreviewPhase::Ready(path)) = self.previews.get(local_id).cloned()
            && path.is_file()
        {
            if crate::platform::apple_photos::preview_cache::reuse_or_discard_preview_cache(
                &path, width, height,
            ) {
                return ApplePreviewRequestAction::Reuse {
                    path,
                    from_ready: true,
                };
            }
            // 低清旧缓存已删除：清掉旧 Ready 占位，继续走重新请求流程。
            self.previews.remove(local_id);
        }
        if dest.is_file()
            && crate::platform::apple_photos::preview_cache::reuse_or_discard_preview_cache(
                dest, width, height,
            )
        {
            self.previews.insert(
                local_id.to_string(),
                ApplePreviewPhase::Ready(dest.to_path_buf()),
            );
            return ApplePreviewRequestAction::Reuse {
                path: dest.to_path_buf(),
                from_ready: false,
            };
        }
        match self.previews.get(local_id) {
            Some(ApplePreviewPhase::Loading) => {
                if backfill_small {
                    self.arm_preview_backfill(local_id);
                }
                return ApplePreviewRequestAction::Ignore;
            }
            Some(
                ApplePreviewPhase::CloudOnly
                | ApplePreviewPhase::Failed(_)
                | ApplePreviewPhase::Canceled,
            ) if !allow_retry => return ApplePreviewRequestAction::Ignore,
            _ => {}
        }
        let (generation, cancel) = self.begin_preview_request_for_entry(local_id, backfill_small);
        self.preview_active_local_id = Some(local_id.to_string());
        self.previews
            .insert(local_id.to_string(), ApplePreviewPhase::Loading);
        ApplePreviewRequestAction::Send {
            generation,
            cancel,
            width,
            height,
            dest: dest.to_path_buf(),
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn content_unverified(&self, apple_active: bool, epoch: u64) -> bool {
        apple_active && (!self.permission_checked || self.checked_epoch != epoch)
    }

    /// 进入 / 切回 Apple 仓库时，只有当前代际已核验且仍可读才允许复用快照。
    pub(crate) fn entry_verified(&self, epoch: u64) -> bool {
        self.permission_checked && self.permission.can_read() && self.checked_epoch == epoch
    }

    /// 已核验可读的内容基线：窗口失焦 / 重激活后的后台静默复核期间继续原样展示，
    /// 只有复核证明权限或可见范围变化时才由结算流程显式失效并收回。
    pub(crate) fn trusted_readable_content(&self) -> bool {
        self.permission_checked
            && self.permission.can_read()
            && self.checked_epoch != APPLE_UNVERIFIED_EPOCH
    }

    /// 严格活动核验闸门：只有前台激活、当前前台代际已核验、权限可读且不在复核
    /// 在途 / 待补查时，才允许发起联网补图、云端预览、导入、筛选等动作。
    pub(crate) fn live_verified(
        &self,
        apple_active: bool,
        active_foreground_epoch: Option<u64>,
    ) -> bool {
        apple_active
            && self.permission_checked
            && self.permission.can_read()
            && self.checking.is_none()
            && !self.recheck_retry.pending
            && active_foreground_epoch.is_some_and(|epoch| self.checked_epoch == epoch)
    }

    /// 展示层是否遮挡为「正在检查照片访问权限…」。
    ///
    /// 已核验结论（含可读网格与已结算的不可读引导）不因窗口失焦 / 重激活而重置；
    /// 仅初始探测、显式作废或权限变化后的重扫期间保持遮挡。
    pub(crate) fn display_unverified(&self, apple_active: bool) -> bool {
        apple_active
            && (!self.permission_checked || self.checked_epoch == APPLE_UNVERIFIED_EPOCH)
    }

    /// 侧栏「iCloud 照片」整块子项（我的相簿及其列表）是否显示。
    pub(crate) fn sidebar_children_visible(
        &self,
        selected: bool,
        can_read: bool,
        unverified: bool,
    ) -> bool {
        selected && self.sidebar_expanded && can_read && !unverified
    }

    /// 权限或范围可能变化时立即收回内容可见性，直到新一轮核验 / 扫描完成。
    pub(crate) fn invalidate_content_verification(&mut self) {
        self.checked_epoch = APPLE_UNVERIFIED_EPOCH;
        self.count_epoch = None;
        self.clear_recheck_retry();
    }

    /// 静默复核遇后台拥塞：保留可信网格、清在途并预约受控退避补查。
    pub(crate) fn defer_recheck_after_congestion(&mut self) -> (u8, u64) {
        self.checking = None;
        self.reset_recheck_hint();
        self.recheck_retry.attempts = self.recheck_retry.attempts.saturating_add(1);
        self.recheck_retry.token = self.recheck_retry.token.wrapping_add(1);
        self.recheck_retry.pending = true;
        (self.recheck_retry.attempts, self.recheck_retry.token)
    }

    /// 复核成功或内容作废：清零退避并作废旧计时回调。
    pub(crate) fn clear_recheck_retry(&mut self) {
        self.recheck_retry.attempts = 0;
        self.recheck_retry.token = self.recheck_retry.token.wrapping_add(1);
        self.recheck_retry.pending = false;
    }

    pub(crate) fn recheck_retry_pending(&self) -> bool {
        self.recheck_retry.pending
    }

    pub(crate) fn recheck_retry_token(&self) -> u64 {
        self.recheck_retry.token
    }

    /// 把核验通过的结算动作落到状态层；返回调用方是否需要取消在途扫描。
    pub(crate) fn apply_checked_action(
        &mut self,
        epoch: u64,
        action: AppleCheckAction,
        has_total: bool,
    ) -> bool {
        self.checking = None;
        self.reset_recheck_hint();
        self.clear_recheck_retry();
        match action {
            AppleCheckAction::Settle => false,
            AppleCheckAction::AdoptRunningScan => {
                self.checked_epoch = epoch;
                if has_total {
                    self.count_epoch = Some(epoch);
                }
                self.scan_epoch = epoch;
                false
            }
            AppleCheckAction::ResumeScan => {
                self.checked_epoch = epoch;
                false
            }
            AppleCheckAction::CancelScanAndReveal => {
                self.checked_epoch = epoch;
                self.count_epoch = Some(epoch);
                true
            }
            AppleCheckAction::RevealOnly => {
                self.checked_epoch = epoch;
                self.count_epoch = Some(epoch);
                false
            }
        }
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
            recheck_retry: Default::default(),
            checking: None,
            recheck_hint_token: 0,
            recheck_hint_for: None,
            recheck_hint_visible: false,
            count_epoch: None,
            view: fullfold_core::apple_photos::ApplePhotosView::All,
            active: false,
            previews: std::collections::HashMap::new(),
            allowed_index: Default::default(),
            videos: std::collections::HashMap::new(),
            live: Default::default(),
            preview_generation: 0,
            preview_cancel: None,
            preview_active_local_id: None,
            preview_request_local_id: None,
            preview_backfill_local_id: None,
            auto: Default::default(),
            auto_retry_armed_until_ms: 0,
            auto_retry_token: 0,
            derived: Default::default(),
            video_generation: 0,
            video_cancel: None,
            video_active_local_id: None,
            media_filter: crate::ui::quiet_gallery_view::AppleMediaFilter::All,
            hide_screenshots: false,
            recently_added_only: false,
            recently_added_ids: Vec::new(),
            layout_mode: crate::ui::quiet_gallery_view::AppleLayoutMode::Justified,
            albums: Vec::new(),
            albums_loaded: false,
            albums_loading: false,
            albums_error: None,
            albums_generation: 0,
            albums_cancel: None,
            album_picker_open: false,
            selected_album_id: None,
            imported_only: false,
            imported_ids: std::collections::HashSet::new(),
            imported_loaded: false,
            imported_loading: false,
            imported_dirty: false,
            imported_error: None,
            imported_generation: 0,
            date_mode: crate::ui::quiet_gallery_view::AppleDateMode::Day,
            aspect_rows: true,
            scope_year: None,
            scope_month: None,
            timeline_limit: crate::ui::quiet_gallery_view::APPLE_TIMELINE_PAGE_SIZE,
            timeline: Default::default(),
            albums_revision: 0,
            imported_revision: 0,
            arrange_menu_open: false,
            filter_menu_open: false,
            sidebar_expanded: true,
            albums_expanded: true,
            albums_show_all: false,
            date_jump_open: false,
            date_picker_year: None,
            date_picker_year_grid: false,
            date_picker_expanded: false,
            date_input_subs: Vec::new(),
            rail_hover_month: None,
            date_from: None,
            date_to: None,
            date_from_input: None,
            date_to_input: None,
            date_range_error: None,
            timeline_scroll: gpui_kit::component::VirtualListScrollHandle::new(),
        }
    }
}

/// 单张 Apple 预览请求的决策结果（由 `ApplePhotosState` 产出、`AppView` 执行）。
#[derive(Debug)]
pub(crate) enum ApplePreviewRequestAction {
    /// 命中达标缓存：`from_ready` 区分内存 `Ready` 与新认领的磁盘缓存。
    Reuse { path: PathBuf, from_ready: bool },
    /// 已有在途请求或终态被自动路径挡住，不发送新任务。
    Ignore,
    /// 已登记新代次与 `Loading`，调用方应发送后台预览任务。
    Send {
        generation: u64,
        cancel: Arc<AtomicBool>,
        width: u32,
        height: u32,
        dest: PathBuf,
    },
}

impl ApplePhotosState {
    pub(crate) fn any_header_menu_open(&self) -> bool {
        self.arrange_menu_open
            || self.filter_menu_open
            || self.date_jump_open
            || self.album_picker_open
    }

    /// 统一关闭所有 Apple 顶栏菜单/日期范围错误/年月轨悬停标签（Esc、点外、切页、设置共用）。
    pub(crate) fn close_header_menus(&mut self) {
        self.arrange_menu_open = false;
        self.filter_menu_open = false;
        self.date_jump_open = false;
        self.date_picker_year = None;
        self.date_picker_year_grid = false;
        self.date_picker_expanded = false;
        self.album_picker_open = false;
        self.date_range_error = None;
        self.rail_hover_month = None;
    }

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

    /// 仅取消在途相簿请求并复位 loading（保留已加载相簿与选簿），用于切走/失活恢复。
    pub(crate) fn cancel_album_request(&mut self) {
        if let Some(cancel) = self.albums_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        if self.albums_loading {
            self.albums_generation = self.albums_generation.wrapping_add(1);
            self.albums_loading = false;
        }
    }

    /// 撤权 / 扫描刷新时清空相簿缓存与选中的相簿，并取消在途请求。
    pub(crate) fn clear_albums(&mut self) {
        if let Some(cancel) = self.albums_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.albums_generation = self.albums_generation.wrapping_add(1);
        self.albums_revision = self.albums_revision.wrapping_add(1);
        self.albums.clear();
        self.recently_added_ids.clear();
        self.recently_added_only = false;
        self.albums_loaded = false;
        self.albums_loading = false;
        self.albums_error = None;
        self.album_picker_open = false;
        self.selected_album_id = None;
        self.albums_show_all = false;
    }

    /// 落地一条相簿后台回包；返回是否改变了需要 `cx.notify()` 的状态。
    ///
    /// - 乱序旧代次直接丢弃，绝不清除新请求的 `albums_loading` 或数据；
    /// - 当前代次若已切走、失活或跨代：复位 `albums_loading` 与取消句柄，但不写入数据也不触发无限重试；
    /// - 若权限已撤销：连同旧相簿与选簿一并清空。
    pub(crate) fn settle_albums_reply(
        &mut self,
        generation: u64,
        epoch: u64,
        repo_matches: bool,
        fg_epoch: Option<u64>,
        result: std::result::Result<fullfold_core::apple_photos::ApplePhotoAlbumsSnapshot, String>,
    ) -> bool {
        if generation != self.albums_generation {
            return false;
        }
        self.albums_loading = false;
        self.albums_cancel = None;
        if !self.permission.can_read() {
            self.clear_albums();
            return true;
        }
        if !repo_matches || fg_epoch != Some(epoch) || epoch != self.checked_epoch {
            return true;
        }
        self.albums_revision = self.albums_revision.wrapping_add(1);
        match result {
            Ok(snapshot) => {
                if let Some(sel) = self.selected_album_id.as_deref()
                    && !snapshot.albums.iter().any(|a| a.id == sel)
                {
                    self.selected_album_id = None;
                }
                self.albums = snapshot.albums;
                self.recently_added_ids = snapshot.recently_added_ids;
                self.albums_loaded = true;
                self.albums_error = None;
            }
            Err(err) => {
                self.albums.clear();
                self.recently_added_ids.clear();
                self.albums_loaded = false;
                self.selected_album_id = None;
                self.albums_error = Some(err);
            }
        }
        true
    }

    /// 切库 / 撤权时清空当前库的已导入集合与筛选态，并作废在途查询。
    pub(crate) fn clear_imported(&mut self) {
        self.imported_revision = self.imported_revision.wrapping_add(1);
        self.imported_generation = self.imported_generation.wrapping_add(1);
        self.imported_ids.clear();
        self.imported_loaded = false;
        self.imported_loading = false;
        self.imported_dirty = false;
        self.imported_error = None;
        self.imported_only = false;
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
            crate::bg::AppleFetchOutcome::TimedOut(message)
            | crate::bg::AppleFetchOutcome::Busy(message)
            | crate::bg::AppleFetchOutcome::Failed(message) => ApplePreviewPhase::Failed(message),
            crate::bg::AppleFetchOutcome::Canceled => unreachable!(),
            crate::bg::AppleFetchOutcome::ReadyBytes(_) => {
                ApplePreviewPhase::Failed(crate::i18n::t("无法读取照片图像").to_string())
            }
        };
        self.previews.insert(local_id, phase);
        true
    }

    /// 时间线滚动的真实内容偏移（像素，向下为正）；用于跨仓库快照恢复。
    pub(crate) fn timeline_scroll_top(&self) -> f32 {
        let y = -self.timeline_scroll.offset().y.as_f32();
        if y.is_finite() { y.max(0.0) } else { 0.0 }
    }

    /// 换库重置：取消旧库任务并保留已推进的代次，避免旧库迟到回包撞上新库重置后的代次。
    pub(crate) fn reset_for_library(&mut self) {
        self.cancel_preview_requests();
        self.cancel_video_request();
        self.cancel_auto_requests();
        self.live.reset();
        let preview_generation = self.preview_generation;
        let video_generation = self.video_generation;
        self.auto.reset_for_library();
        let auto = std::mem::take(&mut self.auto);
        let live = std::mem::take(&mut self.live);
        *self = Self {
            preview_generation,
            video_generation,
            live,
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
            crate::bg::AppleFetchOutcome::TimedOut(message)
            | crate::bg::AppleFetchOutcome::Busy(message)
            | crate::bg::AppleFetchOutcome::Failed(message) => AppleVideoPhase::Failed(message),
            crate::bg::AppleFetchOutcome::Canceled => {
                AppleVideoPhase::Failed(crate::i18n::t("加载已取消").to_string())
            }
            crate::bg::AppleFetchOutcome::ReadyBytes(_) => {
                AppleVideoPhase::Failed(crate::i18n::t("视频原件写入失败").to_string())
            }
        };
        self.videos.insert(local_id, phase);
        true
    }

    /// 活动闸门关闭时安全丢弃同代视频准备结果并复位 `Preparing`，避免界面永久卡死转圈。
    pub(crate) fn drop_video_result(&mut self, local_id: &str, generation: u64) {
        if !self.video_result_current(generation) {
            return;
        }
        if matches!(self.videos.get(local_id), Some(AppleVideoPhase::Preparing)) {
            self.videos.remove(local_id);
        }
        if self.video_active_local_id.as_deref() == Some(local_id) {
            self.video_active_local_id = None;
        }
    }
}
