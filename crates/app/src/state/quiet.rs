//! Quiet gallery state scoped to the main window.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use fullfold_core::apple_photos::{ApplePhotosView, PhotoPermission};
use fullfold_core::config::settings::ExternalRepoKind;
use fullfold_core::quiet_gallery::{QuietGallery, QuietImage};

use crate::ui::quiet_gallery_view::{
    flatten_quiet_images, quiet_owners, quiet_repo_id, QuietGalleryPhase, QuietRepo,
};
use crate::*;

/// 切到 `target_repo` 是否必须发起扫描：切到不同仓库即使旧仓仍 pending 也必须抢占，
/// 只有「仍停留在同一仓库且已有扫描在跑」才跳过。
pub(crate) fn repo_nav_needs_scan(
    current_nav_repo: Option<&str>,
    target_repo: &str,
    pending: bool,
) -> bool {
    !(current_nav_repo == Some(target_repo) && pending)
}

/// 冷启动时把设置里持久化的外部仓库图片数装载成侧栏即时计数。
/// 旧配置没有 `cached_item_count` 时自然缺省为空，等后台静默快刷补齐。
pub(crate) fn persisted_repo_counts(
    repos: &[crate::settings::QuietRepoSettings],
) -> HashMap<String, usize> {
    repos
        .iter()
        .filter(|repo| repo.kind != ExternalRepoKind::ApplePhotos)
        .filter_map(|repo| {
            repo.cached_item_count
                .map(|count| (quiet_repo_id(&repo.path), count))
        })
        .collect()
}

/// 外部仓库列表 → 设置持久化结构（同时保留当前已知的 `cached_item_count`）。
pub(crate) fn repos_to_settings(
    repos: &[QuietRepo],
    counts: &HashMap<String, usize>,
) -> Vec<crate::settings::QuietRepoSettings> {
    repos
        .iter()
        .map(|repo| crate::settings::QuietRepoSettings {
            name: repo.name.clone(),
            path: repo.path.clone(),
            color: repo.color.clone(),
            kind: repo.kind,
            cached_item_count: if repo.kind == ExternalRepoKind::ApplePhotos {
                None
            } else {
                counts.get(&repo.id).copied()
            },
        })
        .collect()
}

/// 写入一次扫描计数；返回计数是否相对缓存值发生变化（决定是否落盘）。
pub(crate) fn apply_repo_count(
    counts: &mut HashMap<String, usize>,
    repo_id: &str,
    count: usize,
) -> bool {
    let previous = counts.insert(repo_id.to_string(), count);
    previous != Some(count)
}

/// 内存快照数量上限：切回仓库复用，但不无限保留访问过的全部仓库。
pub(crate) const MAX_REPO_SNAPSHOTS: usize = 4;
/// 单份快照的图片条数上限；超大数据不常驻复制，避免把整库清单长期留在内存。
pub(crate) const MAX_SNAPSHOT_IMAGES: usize = 50_000;

/// 外部仓库常驻内存快照：切回该仓库时 0ms 恢复原画面与上次滚动位置。
///
/// 内部全部是 `Rc`，克隆/恢复只移动指针；扫描结果落地后仍以最新画面为准。
#[derive(Clone)]
pub(crate) struct QuietRepoSnapshot {
    pub(crate) root: PathBuf,
    pub(crate) gallery: Rc<QuietGallery>,
    pub(crate) flat: Rc<Vec<QuietImage>>,
    pub(crate) owners: Rc<HashMap<String, String>>,
    /// 上次离开时的滚动距离（像素，>= 0）。
    pub(crate) scroll_y: f32,
    pub(crate) scan_ms: u64,
    pub(crate) cache_used: bool,
}

/// Apple 内容尚未通过当前前台代际核验的哨兵：与任何真实前台代际都不相等。
pub(crate) const APPLE_UNVERIFIED_EPOCH: u64 = u64::MAX;

/// 回到前台 / 进入 Apple 仓库时轻量权限核验后的动作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppleCheckAction {
    /// 权限变化 / 不可读 / 范围未知：清空旧内容并按新权限处理。
    Settle,
    /// 已证明授权与可见集合未变且扫描仍在跑：接管旧扫描，不重启。
    AdoptRunningScan,
    /// 权限与可见集合核验通过但尚无画面：恢复快照并启动后台扫描。
    ResumeScan,
    /// 画面已就绪：丢弃跨代的 Limited 扫描，只展示已验证的当前画面。
    CancelScanAndReveal,
    /// 画面已就绪且无 pending 扫描：直接展示已验证画面。
    RevealOnly,
}

/// 纯决策：只有已证明权限与内容未变时才允许接管/展示；否则一律清空重扫。
///
/// 首扫尚未有已就绪画面（`has_gallery == false`）时没有可证明“内容未变”的基线，
/// 即使权限枚举未变也不得接管前一代扫描，必须重新扫描。
pub(crate) fn apple_check_action(
    unchanged: bool,
    permission: PhotoPermission,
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

/// 进入仓库时首帧画面的来源（测试与 devtools 诊断用）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuietEntry {
    /// 内存快照命中：直接原画面 + 原滚动位置。
    Memory,
    /// 磁盘缓存预热：完全无白屏，后台再核对差异。
    Disk,
    /// 首次全新接入且磁盘无缓存：柔和骨架占位。
    Skeleton,
}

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

/// Apple / iCloud 照片只读外部源的界面状态。
pub(crate) struct ApplePhotosState {
    /// 最近一次读取到的系统照片授权状态。
    pub(crate) permission: PhotoPermission,
    /// 是否已向后端查询过授权状态（避免首帧误显示引导）。
    pub(crate) permission_checked: bool,
    /// 正在等待系统授权弹窗返回。
    pub(crate) auth_pending: bool,
    /// 从 App 打开的照片设置返回时重扫，即使授权级别未变。
    pub(crate) recheck_on_activation: bool,
    /// 已验证可继续显示照片内容的 App 前台代际。
    pub(crate) checked_epoch: u64,
    /// 当前照片扫描开始时的前台代际。
    pub(crate) scan_epoch: u64,
    /// (App 前台代际, 扫描代际) 用于合并同一次返回的权限核验。
    pub(crate) checking: Option<(u64, u64)>,
    /// 侧栏汇总数对应的前台代际。
    pub(crate) count_epoch: Option<u64>,
    /// 当前固定视图：全部照片 / 个人收藏。
    pub(crate) view: ApplePhotosView,
    /// 当前加载中的外部仓库是否就是 Apple 照片（决定是否按视图过滤）。
    pub(crate) active: bool,
    /// 高清预览状态（key = localIdentifier）。
    pub(crate) previews: HashMap<String, ApplePreviewPhase>,
    /// Apple 视频按需准备状态（key = localIdentifier）。
    pub(crate) videos: HashMap<String, AppleVideoPhase>,
    /// 预览请求代际：每次切换/重试/取消递增，旧任务结果按代际丢弃。
    pub(crate) preview_generation: u64,
    pub(crate) preview_cancel: Option<Arc<AtomicBool>>,
    /// 当前预览正在请求的 Apple 照片 localIdentifier。
    pub(crate) preview_active_local_id: Option<String>,
    /// 视频按需下载代际与取消开关。
    pub(crate) video_generation: u64,
    pub(crate) video_cancel: Option<Arc<AtomicBool>>,
    pub(crate) video_active_local_id: Option<String>,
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

pub(crate) struct QuietState {
    /// Quiet 图库：已导入仓库列表（侧栏条目来源）、当前所处仓库、行模型与缩略图缓存。
    pub(crate) phase: QuietGalleryPhase,
    pub(crate) root: Option<PathBuf>,
    pub(crate) pending: bool,
    /// 已导入侧栏的 Quiet 仓库（与 settings.quiet_repos 同步持久化）。
    pub(crate) repos: Vec<ui::quiet_gallery_view::QuietRepo>,
    /// 已扫描过仓库的图片计数（侧栏行用；切走不丢，换库时重建）。
    /// 启动时先从设置里的 `cached_item_count` 预填，随后后台静默快刷更新。
    pub(crate) repo_counts: HashMap<String, usize>,
    /// 启动后静默快刷计数正在进行的仓库 id（避免重复派发与重复落盘）。
    pub(crate) count_scans_inflight: HashMap<String, Option<(u64, u64)>>,
    /// 当前扫描结果对应的仓库 id；切仓库后旧结果据此丢弃。
    pub(crate) loaded_repo: Option<String>,
    /// 扫描代际号：切仓库 / 重扫 / 取消都会递增，迟到结果按代际静默丢弃。
    pub(crate) scan_generation: u64,
    /// 平铺视图的图片序列（跨文档去重后按文件名/路径稳定排序）。
    pub(crate) flat: Rc<Vec<fullfold_core::quiet_gallery::QuietImage>>,
    /// 仓库选择器弹窗（+ 菜单 → 导入 Quiet 仓库…）。
    pub(crate) repo_picker: Option<ui::quiet_repo_picker::QuietRepoPicker>,
    /// Obsidian 库选择器弹窗（+ 菜单 → Obsidian 仓库）。
    pub(crate) obsidian_picker: Option<ui::obsidian_picker::ObsidianPicker>,
    /// 最近一次扫描耗时与缓存命中（性能取证用）。
    pub(crate) scan_ms: u64,
    pub(crate) cache_used: bool,
    /// 正在进行的扫描的取消开关（仓库 id + 标志）；重新扫描 / 手动取消 / 离开视图时置位。
    pub(crate) scan_cancel: Option<(String, std::sync::Arc<std::sync::atomic::AtomicBool>)>,
    /// 最近一次取消来自「离开 Quiet 视图」：回到视图时应自动重扫；手动取消则不重扫。
    pub(crate) cancel_auto: bool,
    /// 扫描进度（仅扫描期间有意义，后台 150ms 节流上报）。
    pub(crate) scan_progress: Option<fullfold_core::quiet_gallery::ScanProgress>,
    /// 平铺顺序图片 → 所属文档（rel → 文档相对路径；未归类不在此表）。
    pub(crate) owners: Rc<HashMap<String, String>>,
    /// 按仓库 id 常驻的画面快照：多仓库来回切换不进入 Loading、不丢滚动位置。
    pub(crate) memory: HashMap<String, QuietRepoSnapshot>,
    /// 布局重建完成后要恢复的滚动距离（由 `sync_quiet_layout` 消费）。
    pub(crate) pending_scroll_y: Option<f32>,
    pub(crate) epoch: u64,
    /// Quiet 布局键：(视图模式, 列数, 世代, tile 宽度×2)。
    pub(crate) layout_key: (u8, usize, u64, u32),
    /// 瀑布流卡片矩形（与主图库同一套 masonry）。
    pub(crate) masonry: Rc<Vec<ui::quiet_gallery_view::QuietCardPos>>,
    /// 瀑布流物理分带（虚拟列表的行）。
    pub(crate) bands: Rc<Vec<Vec<ui::quiet_gallery_view::QuietCardPos>>>,
    pub(crate) rows: Rc<Vec<ui::quiet_gallery_view::QuietFlatRow>>,
    pub(crate) sizes: Rc<Vec<Size<Pixels>>>,
    pub(crate) scroll: VirtualListScrollHandle,
    pub(crate) thumbs: ui::quiet_gallery_view::QuietThumbCache,
    /// 选中图片（rel，越界或扫描刷新后自动收敛）。
    pub(crate) selection: Vec<String>,
    /// Shift 连选锚点（rel）。
    pub(crate) anchor_rel: Option<String>,
    /// 当前悬停的平铺下标（空格快看的第二优先目标）。
    pub(crate) hovered: Option<usize>,
    /// 框选状态（与主图库同一套坐标语义）。
    pub(crate) marquee: Option<MarqueeState>,
    pub(crate) marquee_anchor: Option<(Point<Pixels>, Vec<String>)>,
    /// Apple / iCloud 照片只读源状态。
    pub(crate) apple: ApplePhotosState,
}

impl QuietState {
    /// Reset the library-specific view while preserving the original cancellation order.
    pub(crate) fn reset_for_library(&mut self) {
        self.thumbs.clear();
        self.epoch += 1;
        self.layout_key = (0, 0, self.epoch, 0);
        self.phase = QuietGalleryPhase::Hidden;
        self.root = None;
        self.pending = false;
        self.loaded_repo = None;
        self.scan_generation = self.scan_generation.wrapping_add(1);
        self.flat = Rc::new(Vec::new());
        self.obsidian_picker = None;
        self.owners = Rc::new(HashMap::new());
        self.memory.clear();
        self.pending_scroll_y = None;
        self.repo_counts.clear();
        self.count_scans_inflight.clear();
        self.cancel_auto = false;
        self.selection.clear();
        self.anchor_rel = None;
        self.hovered = None;
        self.marquee = None;
        self.marquee_anchor = None;
        self.apple = ApplePhotosState::default();
    }

    /// 切换/重扫目标仓库：递增代际号、立即对齐当前活跃源状态并标记 pending。
    pub(crate) fn begin_scan_target(&mut self, repo_id: &str, is_apple: bool) -> u64 {
        self.scan_generation = self.scan_generation.wrapping_add(1);
        self.loaded_repo = Some(repo_id.to_string());
        self.apple.active = is_apple;
        if !is_apple {
            self.apple.cancel_preview_requests();
            self.apple.cancel_video_request();
        }
        self.pending = true;
        self.scan_generation
    }

    /// 扫描/进度/取消回调的代际与目标仓校验：任一不匹配即静默丢弃。
    pub(crate) fn scan_result_is_current(&self, repo_id: &str, generation: u64) -> bool {
        generation == self.scan_generation && self.loaded_repo.as_deref() == Some(repo_id)
    }

    pub(crate) fn apple_scan_is_current(&self, repo_id: &str, generation: u64, epoch: u64) -> bool {
        self.apple.scan_epoch == epoch && self.scan_result_is_current(repo_id, generation)
    }

    /// 当前仓库的平铺序列：Apple 照片源按视图（全部/收藏）过滤，其它源保持原样。
    pub(crate) fn flat_for(&self, gallery: &QuietGallery) -> Vec<QuietImage> {
        if self.apple.active {
            let all: Vec<QuietImage> = gallery
                .groups
                .iter()
                .flat_map(|group| group.images.iter().cloned())
                .chain(gallery.uncategorized.iter().cloned())
                .collect();
            fullfold_core::apple_photos::filter_by_view(&all, self.apple.view)
        } else {
            flatten_quiet_images(gallery)
        }
    }

    /// Apple 照片当前两个固定视图的计数：(全部照片, 个人收藏)。
    pub(crate) fn apple_view_counts(&self) -> (usize, usize) {
        let QuietGalleryPhase::Ready(gallery) = &self.phase else {
            return (0, 0);
        };
        let all: Vec<QuietImage> = gallery
            .groups
            .iter()
            .flat_map(|group| group.images.iter().cloned())
            .chain(gallery.uncategorized.iter().cloned())
            .collect();
        fullfold_core::apple_photos::view_counts(&all)
    }

    /// 切换 Apple 固定视图并重建平铺列表；返回是否有变化。
    pub(crate) fn set_apple_view(&mut self, view: ApplePhotosView) -> bool {
        if self.apple.view == view {
            return false;
        }
        self.apple.view = view;
        if self.apple.active {
            let QuietGalleryPhase::Ready(gallery) = &self.phase else {
                return true;
            };
            let flat = self.flat_for(gallery);
            self.flat = Rc::new(flat);
            self.owners = Rc::new(HashMap::new());
            self.selection.clear();
            self.anchor_rel = None;
            self.pending_scroll_y = Some(0.0);
            self.bump_layout();
        }
        true
    }

    /// 当前 Quiet 网格的滚动距离（像素，向上为正）；滚动句柄用负 y 表示向下滚动。
    pub(crate) fn scroll_top(&self) -> f32 {
        let y = -self.scroll.offset().y.as_f32();
        if y.is_finite() { y.max(0.0) } else { 0.0 }
    }

    /// 把当前已扫描完成的画面存进按仓库索引的内存缓存（滚动位置一起记住）。
    ///
    /// Apple 照片仅在授权已核验且可读时保留会话内快照；权限变化 / 撤权由
    /// `forget_apple_snapshots` 与 `settle_apple_permission` 清理，绝不跨权限复用。
    pub(crate) fn remember_active_snapshot(&mut self) {
        let Some(repo_id) = self.loaded_repo.clone() else {
            return;
        };
        let is_apple = self.repos.iter().any(|repo| {
            repo.id == repo_id
                && repo.kind == fullfold_core::config::settings::ExternalRepoKind::ApplePhotos
        });
        if is_apple && (!self.apple.permission_checked || !self.apple.permission.can_read()) {
            return;
        }
        let gallery = match &self.phase {
            QuietGalleryPhase::Ready(gallery) => Rc::clone(gallery),
            _ => return,
        };
        if gallery.total_images > MAX_SNAPSHOT_IMAGES {
            self.memory.remove(&repo_id);
            return;
        }
        let Some(root) = self.root.clone() else {
            return;
        };
        if !self.memory.contains_key(&repo_id) && self.memory.len() >= MAX_REPO_SNAPSHOTS {
            let oldest = self.memory.keys().find(|key| *key != &repo_id).cloned();
            if let Some(oldest) = oldest {
                self.memory.remove(&oldest);
            }
        }
        let snapshot = QuietRepoSnapshot {
            root,
            gallery,
            flat: Rc::clone(&self.flat),
            owners: Rc::clone(&self.owners),
            scroll_y: self.scroll_top(),
            scan_ms: self.scan_ms,
            cache_used: self.cache_used,
        };
        self.memory.insert(repo_id, snapshot);
    }

    /// 清理所有 Apple 照片内存快照：撤权 / 权限范围收窄 / 从系统设置返回时调用。
    pub(crate) fn forget_apple_snapshots(&mut self) {
        let apple_ids: Vec<String> = self
            .repos
            .iter()
            .filter(|repo| {
                repo.kind == fullfold_core::config::settings::ExternalRepoKind::ApplePhotos
            })
            .map(|repo| repo.id.clone())
            .collect();
        for id in apple_ids {
            self.memory.remove(&id);
        }
    }

    pub(crate) fn has_snapshot(&self, repo_id: &str) -> bool {
        self.memory.contains_key(repo_id)
    }

    /// 仓库被移除 / 换库时同步清理内存缓存，避免下次误命中已失效仓库。
    pub(crate) fn forget_repo(&mut self, repo_id: &str) {
        self.memory.remove(repo_id);
    }

    /// 内存快照命中：直接回到 Ready 原画面，绝不经过 Loading。
    pub(crate) fn restore_snapshot(&mut self, repo_id: &str) -> bool {
        let Some(snapshot) = self.memory.get(repo_id).cloned() else {
            return false;
        };
        self.loaded_repo = Some(repo_id.to_string());
        self.root = Some(snapshot.root);
        // 复用快照里的清单指针，不再深拷贝全量 QuietImage；滚动位置随布局恢复。
        self.flat = snapshot.flat;
        self.owners = snapshot.owners;
        self.phase = QuietGalleryPhase::Ready(snapshot.gallery);
        self.scan_ms = snapshot.scan_ms;
        self.cache_used = snapshot.cache_used;
        self.pending = true;
        self.pending_scroll_y = Some(snapshot.scroll_y);
        self.bump_layout();
        self.clamp_selection();
        true
    }

    /// 磁盘缓存预热：用上次落盘的索引立即铺满画面（不遍历文件系统、不进入 Loading）。
    pub(crate) fn show_cached_gallery(
        &mut self,
        repo_id: &str,
        root: PathBuf,
        gallery: QuietGallery,
    ) {
        let flat = self.flat_for(&gallery);
        let gallery = Rc::new(gallery);
        self.loaded_repo = Some(repo_id.to_string());
        self.root = Some(root);
        self.flat = Rc::new(flat);
        self.owners = Rc::new(quiet_owners(&gallery));
        self.phase = QuietGalleryPhase::Ready(gallery);
        self.scan_ms = 0;
        self.cache_used = true;
        self.pending = true;
        self.pending_scroll_y = Some(0.0);
        self.bump_layout();
        self.clamp_selection();
    }

    /// 进入某个仓库的首帧：内存快照 → 磁盘缓存 → 柔和骨架。
    ///
    /// 无论走哪条路都会置 `pending = true`，调用方随后派发后台静默增量扫描。
    pub(crate) fn begin_repo(
        &mut self,
        repo_id: &str,
        disk: Option<(PathBuf, QuietGallery)>,
    ) -> QuietEntry {
        self.remember_active_snapshot();
        // 切到另一个仓库时旧选区不再有意义；同一仓库来回切换则保留选择。
        if self.loaded_repo.as_deref() != Some(repo_id) {
            self.selection.clear();
            self.anchor_rel = None;
        }
        self.pending = true;
        self.scan_progress = None;
        if self.restore_snapshot(repo_id) {
            return QuietEntry::Memory;
        }
        if let Some((root, gallery)) = disk {
            self.show_cached_gallery(repo_id, root, gallery);
            return QuietEntry::Disk;
        }
        self.start_loading_repo(repo_id);
        QuietEntry::Skeleton
    }

    /// 权限变化 / 范围变化 / 范围未知时清空 Apple 可展示内容与复用来源：
    /// 列表、快照、计数、预览、缩略图全部收回，并推进扫描代际让旧回包失效。
    /// 新扫描结果落地前 `content_unverified` 保持为真。
    pub(crate) fn prepare_apple_rescan(&mut self, repo_id: &str) {
        self.forget_apple_snapshots();
        self.repo_counts.remove(repo_id);
        self.apple.count_epoch = None;
        // 先推进预览 / 视频代际并撤销在途任务，再清空结果，旧回包无法回填。
        self.apple.cancel_preview_requests();
        self.apple.cancel_video_request();
        self.apple.previews.clear();
        self.apple.videos.clear();
        self.apple.checking = None;
        self.apple.invalidate_content_verification();
        self.thumbs.clear();
        self.scan_generation = self.scan_generation.wrapping_add(1);
        self.start_loading_repo(repo_id);
    }

    pub(crate) fn start_loading_repo(&mut self, repo_id: &str) {
        self.loaded_repo = Some(repo_id.to_string());
        self.phase = QuietGalleryPhase::Loading;
        self.root = None;
        self.flat = Rc::new(Vec::new());
        self.owners = Rc::new(HashMap::new());
        self.selection.clear();
        self.anchor_rel = None;
        self.pending_scroll_y = None;
        self.bump_layout();
    }

    /// 扫描结果落地。返回 `true` 表示画面确实发生了变化。
    ///
    /// 无差异时什么都不动（不重排、不重建布局、不重置滚动）；有差异时也保留用户
    /// 当前滚动位置，只平滑替换列表与失效图片的缩略图。
    pub(crate) fn commit_scan(
        &mut self,
        repo_id: &str,
        root: PathBuf,
        gallery: QuietGallery,
    ) -> bool {
        let unchanged = self.loaded_repo.as_deref() == Some(repo_id)
            && self.root.as_deref() == Some(root.as_path())
            && matches!(&self.phase, QuietGalleryPhase::Ready(old) if **old == gallery);
        if unchanged {
            return false;
        }
        let changed = self.changed_thumb_paths(&root, &gallery);
        self.thumbs.invalidate_paths(&changed);
        let scroll_y = self.scroll_top();
        let flat = self.flat_for(&gallery);
        let gallery = Rc::new(gallery);
        self.root = Some(root);
        self.flat = Rc::new(flat);
        self.owners = Rc::new(quiet_owners(&gallery));
        self.phase = QuietGalleryPhase::Ready(gallery);
        self.pending_scroll_y = Some(scroll_y);
        self.bump_layout();
        self.clamp_selection();
        true
    }

    pub(crate) fn bump_layout(&mut self) {
        self.epoch += 1;
        self.layout_key = (0, 0, self.epoch, 0);
    }

    /// 新旧图库对比：mtime / 大小变化或增删的图片路径（缩略图需要失效）。
    fn changed_thumb_paths(
        &self,
        root: &std::path::Path,
        gallery: &QuietGallery,
    ) -> HashSet<std::path::PathBuf> {
        let QuietGalleryPhase::Ready(old) = &self.phase else {
            return HashSet::new();
        };
        let old_images: HashMap<&str, &QuietImage> = old
            .groups
            .iter()
            .flat_map(|group| group.images.iter())
            .chain(old.uncategorized.iter())
            .map(|image| (image.rel.as_str(), image))
            .collect();
        let mut changed = HashSet::new();
        for image in gallery
            .groups
            .iter()
            .flat_map(|group| group.images.iter())
            .chain(gallery.uncategorized.iter())
        {
            match old_images.get(image.rel.as_str()) {
                Some(previous) if previous.mtime == image.mtime && previous.size == image.size => {}
                _ => {
                    changed.insert(image.thumb_source(root));
                }
            }
        }
        let new_rels: HashSet<&str> = gallery
            .groups
            .iter()
            .flat_map(|group| group.images.iter())
            .chain(gallery.uncategorized.iter())
            .map(|image| image.rel.as_str())
            .collect();
        for (rel, image) in &old_images {
            if !new_rels.contains(rel) {
                changed.insert(image.thumb_source(root));
            }
        }
        changed
    }

    /// 选中集合里第一张的平铺下标（用于空格 / 回车目标）。
    pub(crate) fn selected_flat_index(&self) -> Option<usize> {
        let rel = self.selection.first()?;
        self.flat.iter().position(|image| &image.rel == rel)
    }

    /// 扫描刷新后收敛选区：不存在的 rel 直接移除，避免信息栏停在旧图上。
    pub(crate) fn clamp_selection(&mut self) {
        if self.selection.is_empty() {
            return;
        }
        let alive: HashSet<&str> = self.flat.iter().map(|image| image.rel.as_str()).collect();
        self.selection.retain(|rel| alive.contains(rel.as_str()));
        if self
            .anchor_rel
            .as_deref()
            .is_some_and(|rel| !alive.contains(rel))
        {
            self.anchor_rel = None;
        }
    }
}

/// 库内相对路径 → 绝对路径（与核心 `QuietImage::abs_path` 同一口径）。
fn quiet_abs_path(root: &std::path::Path, rel: &str) -> std::path::PathBuf {
    let mut path = root.to_path_buf();
    for part in rel.split('/') {
        if !part.is_empty() && part != "." {
            path.push(part);
        }
    }
    path
}

#[cfg(test)]
#[path = "../../tests/unit/quiet_repo_count_tests.rs"]
mod repo_count_tests;
