//! Quiet gallery state scoped to the main window.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, atomic::AtomicBool};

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
    /// Eagle 可见文件夹导航随快照保留；其他来源为 None。
    pub(crate) eagle_folders: Option<crate::bg::EagleFolderNav>,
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

pub(crate) use crate::state::apple_preview::{
    apple_check_action, AppleAllowedIndex, ApplePreviewPhase, ApplePreviewRequestAction,
    AppleVideoPhase,
};

/// iCloud 照片只读外部源的界面状态。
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
    /// 静默复核后台拥塞后的受控退避状态（保留旧网格但严格动作门继续拦截）。
    pub(crate) recheck_retry: super::apple_preview::AppleRecheckRetry,
    /// (App 前台代际, 扫描代际) 用于合并同一次返回的权限核验。
    pub(crate) checking: Option<(u64, u64)>,
    /// 切回复查延迟提示计时令牌：递增即作废旧计时回调。
    pub(crate) recheck_hint_token: u64,
    /// 当前复查延迟提示绑定的检查 `(前台代际, 扫描代次)`；`None` 表示不延迟。
    pub(crate) recheck_hint_for: Option<(u64, u64)>,
    /// 复查延迟计时已到：遮挡层可显示原来的检查文字。
    pub(crate) recheck_hint_visible: bool,
    /// 侧栏汇总数对应的前台代际。
    pub(crate) count_epoch: Option<u64>,
    /// 当前固定视图：全部照片 / 个人收藏。
    pub(crate) view: ApplePhotosView,
    /// 当前加载中的外部仓库是否就是 Apple 照片（决定是否按视图过滤）。
    pub(crate) active: bool,
    /// 高清预览状态（key = localIdentifier）。
    pub(crate) previews: HashMap<String, ApplePreviewPhase>,
    /// 当前可见 Apple 图片白名单（O(1) 查表，按 flat revision 惰性重建）。
    pub(crate) allowed_index: std::cell::RefCell<AppleAllowedIndex>,
    /// Apple 视频按需准备状态（key = localIdentifier）。
    pub(crate) videos: HashMap<String, AppleVideoPhase>,
    /// 实况照片大图预览播放状态机（静态主图 / 加载 / 原位播放 / 云端降级）。
    pub(crate) live: super::apple_live::AppleLiveState,
    /// 预览请求代际：每次切换/重试/取消递增，旧任务结果按代际丢弃。
    pub(crate) preview_generation: u64,
    pub(crate) preview_cancel: Option<Arc<AtomicBool>>,
    /// 当前预览正在请求的 Apple 照片 localIdentifier。
    pub(crate) preview_active_local_id: Option<String>,
    /// 当前预览请求绑定的资产身份（与代际一起校验，防止同代串到别的照片）。
    pub(crate) preview_request_local_id: Option<String>,
    /// 当前预览代次成功后是否回填缺失的小图（仅云朵 / 重试显式入口登记）。
    pub(crate) preview_backfill_local_id: Option<String>,
    /// 当前屏自动补图状态（与手动预览的取消对象、代次完全分开）。
    pub(crate) auto: super::apple_auto::AppleAutoState,
    /// 自动补图退避计时已预约到期时间与令牌（合并重复计时器）。
    pub(crate) auto_retry_armed_until_ms: u64,
    pub(crate) auto_retry_token: u64,
    /// 头栏/侧栏/相簿派生计数缓存（O(1) 每帧读取）。
    pub(crate) derived: super::apple_derived::AppleDerivedCache,
    /// 视频按需下载代际与取消开关。
    pub(crate) video_generation: u64,
    pub(crate) video_cancel: Option<Arc<AtomicBool>>,
    pub(crate) video_active_local_id: Option<String>,
    /// iCloud 照片媒体类型筛选（全部 / 视频 / 截屏；收藏由顶栏视图切换承担）。
    pub(crate) media_filter: ui::quiet_gallery_view::AppleMediaFilter,
    /// 隐藏截屏开关（开启时若当前在「截屏」筛选则自动回退全部）。
    pub(crate) hide_screenshots: bool,
    /// 仅看系统真实「最近添加」智能相簿（`SmartAlbumRecentlyAdded`，绝不用拍摄时间冒充）。
    pub(crate) recently_added_only: bool,
    pub(crate) recently_added_ids: Vec<String>,
    /// 照片排列方式：等高 · 原比例 / 瀑布流 / 方格。
    pub(crate) layout_mode: ui::quiet_gallery_view::AppleLayoutMode,
    /// 按需读取的当前授权范围内用户相簿列表与状态（仅在权限/可见集合变化时清空）。
    pub(crate) albums: Vec<fullfold_core::apple_photos::ApplePhotoAlbum>,
    pub(crate) albums_loaded: bool,
    pub(crate) albums_loading: bool,
    pub(crate) albums_error: Option<String>,
    pub(crate) albums_generation: u64,
    pub(crate) albums_cancel: Option<Arc<AtomicBool>>,
    pub(crate) album_picker_open: bool,
    pub(crate) selected_album_id: Option<String>,
    /// 仅看当前资料库已导入（带真实 `apple-photo://` 来源标识且未删除）的照片/视频。
    pub(crate) imported_only: bool,
    pub(crate) imported_ids: HashSet<String>,
    pub(crate) imported_loaded: bool,
    pub(crate) imported_loading: bool,
    pub(crate) imported_dirty: bool,
    pub(crate) imported_error: Option<String>,
    pub(crate) imported_generation: u64,
    /// iCloud 照片日期浏览粒度（按年 / 按月 / 按日 / 连续）。
    pub(crate) date_mode: ui::quiet_gallery_view::AppleDateMode,
    /// 按日模式下是否使用等高 · 原比例排布（`false` 为方格）。
    pub(crate) aspect_rows: bool,
    /// 钻取的年份 / 年月过滤范围。
    pub(crate) scope_year: Option<i32>,
    pub(crate) scope_month: Option<(i32, u32)>,
    /// 旧分页字段（兼容保留；虚拟时间线不再按 400 截断）。
    pub(crate) timeline_limit: usize,
    /// 时间线分组与虚拟布局缓存（四模式 × 三排列共享）。
    pub(crate) timeline: ui::quiet_gallery_view::AppleTimelineStore,
    /// 相簿集合版本：任何相簿/最近添加刷新都会推进，用于失效分组缓存。
    pub(crate) albums_revision: u64,
    /// 已导入集合版本。
    pub(crate) imported_revision: u64,
    /// 单行工具栏下拉菜单：浏览方式 / 筛选（其余两个沿用日期与相簿面板状态）。
    pub(crate) arrange_menu_open: bool,
    pub(crate) filter_menu_open: bool,
    /// 「iCloud 照片」整块子项与「我的相簿」分区展开态；大清单默认收起其余项。
    pub(crate) sidebar_expanded: bool,
    pub(crate) albums_expanded: bool,
    pub(crate) albums_show_all: bool,
    /// 快捷日期跳转与范围筛选面板是否展开。
    pub(crate) date_jump_open: bool,
    /// 日期选择器浏览态（年份 / 年份网格 / 范围展开）与输入变更订阅。
    pub(crate) date_picker_year: Option<i32>,
    pub(crate) date_picker_year_grid: bool,
    pub(crate) date_picker_expanded: bool,
    pub(crate) date_input_subs: Vec<gpui_kit::Subscription>,
    /// 右侧年月导航当前悬停月份（用于显示标签）。
    pub(crate) rail_hover_month: Option<(i32, u32)>,
    /// 自定义起止日期筛选（含边界，均在按年/按月/按日/连续模式下生效，不改原件与选区）。
    pub(crate) date_from: Option<(i32, u32, u32)>,
    pub(crate) date_to: Option<(i32, u32, u32)>,
    pub(crate) date_from_input: Option<Entity<gpui_kit::component::input::InputState>>,
    pub(crate) date_to_input: Option<Entity<gpui_kit::component::input::InputState>>,
    pub(crate) date_range_error: Option<String>,
    /// 时间线虚拟列表滚动句柄：退出快看或详情后保留原滚动位置。
    pub(crate) timeline_scroll: VirtualListScrollHandle,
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
    /// 可见清单 revision：每次 `set_flat` 递增，供 Apple 白名单索引 O(1) 失效判断。
    pub(crate) flat_revision: u64,
    /// 仓库选择器弹窗（+ 菜单 → 导入 Quiet 仓库…）。
    pub(crate) repo_picker: Option<ui::quiet_repo_picker::QuietRepoPicker>,
    /// Obsidian 库选择器弹窗（+ 菜单 → Obsidian 仓库）。
    pub(crate) obsidian_picker: Option<ui::obsidian_picker::ObsidianPicker>,
    pub(crate) external_mount: Option<ui::quiet_modal::ExternalMountDialog>, pub(crate) offline_notice: Option<String>,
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
    /// iCloud 照片只读源状态。
    pub(crate) apple: ApplePhotosState,
    /// 外部 Folder 图片标签：仅当前选中图的核对结果与迟到隔离状态。
    pub(crate) external_tags: super::quiet_external_tags::QuietExternalTagsState,
    /// 外部 Folder 跨目录标签筛选状态。
    pub(crate) folder_filter: super::quiet_folder_filter::QuietFolderFilterState,
    /// 从外部搜索结果跳转过来时待定位的图片：`(repo_id, rel)`，扫描结果落地后消费一次。
    pub(crate) pending_reveal: Option<(String, String)>,
    /// Eagle 当前仓库的可见文件夹树与素材归属（来自后台内存目录；其他来源为 None）。
    pub(crate) eagle_folders: Option<crate::bg::EagleFolderNav>,
}

impl QuietState {
    /// 替换当前可见平铺清单并推进 revision（所有赋值必须经此收口）。
    pub(crate) fn set_flat(&mut self, flat: Rc<Vec<fullfold_core::quiet_gallery::QuietImage>>) {
        self.flat = flat;
        self.flat_revision = self.flat_revision.wrapping_add(1);
    }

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
        self.set_flat(Rc::new(Vec::new()));
        self.obsidian_picker = None; self.external_mount = None; self.offline_notice = None;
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
        self.apple.reset_for_library();
        self.external_tags.reset_for_library();
        self.folder_filter.reset();
        self.pending_reveal = None;
        self.eagle_folders = None;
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
        self.apple.cancel_auto_requests();
        if is_apple {
            self.apple.invalidate_auto_failures();
            self.thumbs.clear_apple_failures();
        }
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
    /// 只在图库 Rc 变化时遍历一次，之后 O(1) 读取缓存。
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn apple_view_counts(&mut self) -> (usize, usize) {
        let phase = &self.phase;
        self.apple.derived.view_counts(phase)
    }

    pub(crate) fn apple_view_counts_cached(&self) -> (usize, usize) { self.apple.derived.cached_view_counts(&self.phase) }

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
            self.set_flat(Rc::new(flat));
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
        let scroll_y = if is_apple && self.apple.timeline.has_layout() {
            self.apple.timeline_scroll_top()
        } else {
            self.scroll_top()
        };
        let snapshot = QuietRepoSnapshot {
            root,
            gallery,
            flat: Rc::clone(&self.flat),
            owners: Rc::clone(&self.owners),
            scroll_y,
            scan_ms: self.scan_ms,
            cache_used: self.cache_used,
            eagle_folders: self.eagle_folders.clone(),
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

    /// 撤挂当前正在展示的仓库后收起画面，并清掉只属于该仓库的 Eagle 文件夹树。
    /// 未卸载当前仓库时保持现状，避免误清其他仓库的目录导航。
    pub(crate) fn hide_if_loaded(&mut self, repo_id: &str) -> bool {
        if self.loaded_repo.as_deref() != Some(repo_id) {
            return false;
        }
        self.loaded_repo = None;
        self.pending = false;
        self.phase = QuietGalleryPhase::Hidden;
        self.root = None;
        self.set_flat(Rc::new(Vec::new()));
        self.owners = Rc::new(HashMap::new());
        self.pending_scroll_y = None;
        self.thumbs.clear();
        self.epoch += 1;
        self.layout_key = (0, 0, self.epoch, 0);
        self.eagle_folders = None;
        self.apple.derived.clear();
        self.apple.cancel_auto_requests();
        self.apple.invalidate_auto_failures();
        self.thumbs.clear_apple_failures();
        true
    }

    /// 内存快照命中：直接回到 Ready 原画面，绝不经过 Loading。
    pub(crate) fn restore_snapshot(&mut self, repo_id: &str) -> bool {
        let Some(snapshot) = self.memory.get(repo_id).cloned() else {
            return false;
        };
        self.loaded_repo = Some(repo_id.to_string());
        self.root = Some(snapshot.root);
        // 复用快照里的清单指针，不再深拷贝全量 QuietImage；滚动位置随布局恢复。
        self.set_flat(snapshot.flat);
        self.owners = snapshot.owners;
        self.phase = QuietGalleryPhase::Ready(snapshot.gallery);
        self.scan_ms = snapshot.scan_ms;
        self.cache_used = snapshot.cache_used;
        self.eagle_folders = snapshot.eagle_folders;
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
        self.set_flat(Rc::new(flat));
        self.owners = Rc::new(quiet_owners(&gallery));
        self.phase = QuietGalleryPhase::Ready(gallery);
        self.scan_ms = 0;
        self.cache_used = true;
        self.eagle_folders = None;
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
            self.external_tags.clear();
            self.folder_filter.reset();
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
        // 先推进预览 / 视频 / 自动补图代际并撤销在途任务，再清空结果，旧回包无法回填。
        self.apple.cancel_auto_requests();
        self.apple.invalidate_auto_failures();
        self.apple.cancel_preview_requests();
        self.apple.cancel_video_request();
        self.apple.previews.clear();
        self.apple.videos.clear();
        self.apple.checking = None;
        self.apple.reset_recheck_hint();
        self.apple.invalidate_content_verification();
        self.thumbs.clear();
        self.scan_generation = self.scan_generation.wrapping_add(1);
        self.start_loading_repo(repo_id);
    }

    pub(crate) fn start_loading_repo(&mut self, repo_id: &str) {
        self.apple.cancel_auto_requests();
        self.external_tags.clear();
        self.folder_filter.reset();
        self.loaded_repo = Some(repo_id.to_string());
        self.phase = QuietGalleryPhase::Loading;
        self.root = None;
        self.eagle_folders = None;
        self.set_flat(Rc::new(Vec::new()));
        self.owners = Rc::new(HashMap::new());
        self.apple.derived.clear();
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
        self.apple.cancel_auto_requests();
        let is_apple = self.apple.active;
        if is_apple {
            self.apple.invalidate_auto_failures();
            self.thumbs.clear_apple_failures();
        }
        let changed = self.changed_thumb_paths(&root, &gallery);
        self.thumbs.invalidate_paths(&changed);
        // 扫描内容变化后旧标签视图作废，避免展示过期结果。
        // 跨目录筛选若仍有效则保留：把新的原目录清单更新进保存的快照，
        // 当前已落地的筛选结果（flat/items）保持同一轮对齐；未落地时展示新原目录，
        // 等筛选回包再替换。这样首次扫描 Loading 期间启动筛选时，扫描与筛选
        // 两种到达顺序都不会把列表与来源映射错位。
        self.external_tags.clear();
        let scroll_y = if is_apple && self.apple.timeline.has_layout() {
            self.apple.timeline_scroll_top()
        } else {
            self.scroll_top()
        };
        let flat = Rc::new(self.flat_for(&gallery));
        let gallery = Rc::new(gallery);
        let owners = Rc::new(quiet_owners(&gallery));
        let filter_active = self.folder_filter.active();
        if filter_active {
            if let Some(saved) = self.folder_filter.saved.as_mut() {
                saved.flat = Rc::clone(&flat);
                saved.owners = Rc::clone(&owners);
            }
            if !self.folder_filter.results_applied {
                self.set_flat(flat);
                self.owners = owners;
            }
        } else {
            self.set_flat(flat);
            self.owners = owners;
        }
        self.root = Some(root);
        self.phase = QuietGalleryPhase::Ready(gallery);
        // iCloud 时间线按锚点卡片在布局重建后恢复滚动，不写入旧像素距离以免强拉回顶部。
        if !is_apple {
            self.pending_scroll_y = Some(scroll_y);
        }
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
        let key = self.selection.first()?;
        self.index_by_key(key)
    }

    /// 扫描刷新后收敛选区：不存在的 rel 直接移除，避免信息栏停在旧图上。
    pub(crate) fn clamp_selection(&mut self) {
        if self.selection.is_empty() && self.anchor_rel.is_none() {
            return;
        }
        let alive: HashSet<String> = (0..self.flat.len())
            .filter_map(|ix| self.item_key(ix))
            .collect();
        self.selection.retain(|key| alive.contains(key));
        if self
            .anchor_rel
            .as_deref()
            .is_some_and(|key| !alive.contains(key))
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
