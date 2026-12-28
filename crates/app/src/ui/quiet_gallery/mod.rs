//! Quiet 图库视图：只读浏览已导入 Quiet 仓库里的图片。
//!
//! 排版与主图库同源：真瀑布流按图片真实宽高比排布，行 / 列表模式与图库等高；
//! 底部留出安全区，缩略图走有界 LRU。扫描与增量缓存都在
//! `fullfold_core::quiet_gallery` 与后台线程完成；这里只负责排版、缩略图请求与交互。
//! 不做轮询：进入仓库与手动刷新触发扫描。

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use fullfold_core::config::settings::ExternalRepoKind;
use fullfold_core::quiet_gallery::{QuietGallery, QuietImage};

#[cfg(test)]
pub(crate) use cards::quiet_video_duration_label_for_test;
use crate::palette::inner_border_radius;
use crate::ui::metrics;
use crate::ui::skeleton;
use crate::ui::widgets::*;
use crate::AppView;
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// 已导入侧栏的外部只读仓库（Quiet / Obsidian / 本机文件夹 / Eagle 共用同一套看图管线）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QuietRepo {
    /// 稳定 id：库根路径的规范化写法（Windows 小写、`/` 分隔）。
    pub id: String,
    /// 显示名（仓库名；同名不同路径的仓库可同时挂载）。
    pub name: String,
    /// 仓库根路径（Obsidian 为库根，扫描时才解析默认附件目录）。
    pub path: String,
    /// 用户选择的图标颜色。
    pub color: Option<String>,
    /// 外部仓库类型：决定图标、扫描方式与默认色。
    pub kind: ExternalRepoKind,
    /// 目录当前是否存在（启动 / 导入 / 扫描后校验；失效行可右键移除）。
    pub available: bool,
}

/// 仓库 id：路径规范化（能 canonicalize 就取真实路径；剥掉 Windows verbatim 前缀；
/// Windows 统一小写），保证同一库无论从设置还是 quiet CLI 进来都得到同一个 id。
pub(crate) fn quiet_repo_id(path: &str) -> String {
    fullfold_core::external_presets::normalize_repo_path_key(path)
}

/// 库根目录是否可用（一次 `is_dir`，不做递归探测）。
pub(crate) fn quiet_repo_available(path: &str) -> bool {
    let trimmed = path.trim();
    if trimmed == fullfold_core::config::settings::APPLE_PHOTOS_REPO_PATH {
        return crate::platform::apple_photos::supported();
    }
    Path::new(trimmed).is_dir()
}

/// Eagle 库根可用性（只做三次元数据探测，不解析整库、不做全库扫描）。
pub(crate) fn eagle_repo_available(path: &str) -> bool {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return false;
    }
    let root = Path::new(trimmed);
    root.is_dir()
        && std::fs::symlink_metadata(
            root.join(fullfold_core::quiet_gallery::EAGLE_METADATA_FILE),
        )
        .is_ok_and(|meta| meta.is_file())
        && std::fs::symlink_metadata(
            root.join(fullfold_core::quiet_gallery::EAGLE_IMAGES_DIR),
        )
        .is_ok_and(|meta| meta.is_dir())
}

/// 外部仓库可用性：Eagle 额外要求库头与 images 目录存在。
pub(crate) fn external_repo_available(kind: ExternalRepoKind, path: &str) -> bool {
    if kind == ExternalRepoKind::Eagle {
        eagle_repo_available(path)
    } else if kind == ExternalRepoKind::Folder || kind.is_local_preset() {
        // 目录存在且当前可读（权限丢失/断盘时转为温和离线态）。
        quiet_repo_available(path) && std::fs::read_dir(path).is_ok()
    } else {
        quiet_repo_available(path)
    }
}

/// 追加仓库：仅按路径（id）去重，同名不同路径允许同时挂载。
pub(crate) fn push_quiet_repo(
    repos: &mut Vec<QuietRepo>,
    kind: ExternalRepoKind,
    name: &str,
    path: &str,
) -> (usize, bool) {
    let path = path.trim().to_string();
    let mut name = name.trim().to_string();
    if name.is_empty() {
        name = Path::new(&path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| kind.as_str().to_string());
    }
    let id = quiet_repo_id(&path);
    if let Some(ix) = repos.iter().position(|r| r.id == id) {
        return (ix, false);
    }
    repos.push(QuietRepo {
        available: external_repo_available(kind, &path),
        id,
        name,
        path,
        color: None,
        kind,
    });
    (repos.len() - 1, true)
}

/// 每个仓库独立的增量索引缓存文件名（可随时删除重建）。
pub(crate) fn quiet_repo_cache_name(repo_id: &str) -> String {
    let digest = fullfold_core::quiet_gallery::thumbnail_key(Path::new(repo_id));
    format!("quiet-gallery-{}.json", &digest[..16])
}

/// 平铺网格行：`start` 为瀑布流的分带下标，或行/列表模式该行首张图片的下标。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct QuietFlatRow {
    pub start: usize,
}

/// 按列数把全部图片切成等长卡片行（剩余不足一行的照常占一行）。
pub(crate) fn build_flat_rows(total: usize, cols: usize) -> Vec<QuietFlatRow> {
    let cols = cols.max(1);
    let mut rows = Vec::new();
    let mut start = 0;
    while start < total {
        rows.push(QuietFlatRow { start });
        start += cols;
    }
    rows
}

/// 全部图片铺平：跨分组去重（同一图片被多篇文档引用只出现一次），
/// 按（文件名，相对路径）稳定排序，保证同一库每次扫描顺序一致。
pub(crate) fn flatten_quiet_images(gallery: &QuietGallery) -> Vec<QuietImage> {
    let mut by_rel: BTreeMap<&str, &QuietImage> = BTreeMap::new();
    for image in gallery
        .groups
        .iter()
        .flat_map(|group| group.images.iter())
        .chain(gallery.uncategorized.iter())
    {
        by_rel.entry(image.rel.as_str()).or_insert(image);
    }
    let mut images: Vec<QuietImage> = by_rel.into_values().cloned().collect();
    images.sort_by(|a, b| {
        (
            a.name.to_lowercase(),
            a.rel.to_lowercase(),
            a.rel.as_str(),
        )
            .cmp(&(b.name.to_lowercase(), b.rel.to_lowercase(), b.rel.as_str()))
    });
    images
}

/// 平铺顺序图片 → 所属文档（rel → 文档相对路径）；同一图片被多篇文档引用时取第一篇。
pub(crate) fn quiet_owners(gallery: &QuietGallery) -> HashMap<String, String> {
    let mut owners = HashMap::new();
    for group in &gallery.groups {
        for image in &group.images {
            owners
                .entry(image.rel.clone())
                .or_insert_with(|| group.doc_rel.clone());
        }
    }
    owners
}

/// Quiet 图库入口的加载阶段；`Hidden` 表示入口整个不出现。
#[derive(Clone, Default)]
pub(crate) enum QuietGalleryPhase {
    #[default]
    Hidden,
    Loading,
    /// 用户手动取消了扫描：显示专属「已暂停」态 + 重新扫描入口。
    Paused,
    Ready(Rc<QuietGallery>),
    Error(String),
}

impl QuietGalleryPhase {
    /// 取消扫描后收敛阶段：已有结果与「已暂停」必须保留，其余才回隐藏态。
    pub(crate) fn settle_after_cancel(&mut self) {
        if !matches!(self, QuietGalleryPhase::Ready(_) | QuietGalleryPhase::Paused) {
            *self = QuietGalleryPhase::Hidden;
        }
    }

    pub(crate) fn total(&self) -> Option<usize> {
        match self {
            QuietGalleryPhase::Ready(g) => Some(g.total_images),
            _ => None,
        }
    }
}

/// 缩略图请求优先级：可见行插到队首，预取排到队尾并随换窗取消。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuietThumbPriority {
    Visible,
    Prefetch,
}

/// Quiet 图片缩略图缓存：键是（绝对路径, px），有界 LRU（超过上限只淘汰最久未用）。
///
/// 请求先进 UI 侧有界队列再按序派发给后台：快速滚动时只保留最新方向窗口内的排队项，
/// 离开窗口的直接丢弃；已派发的少量在途任务无法撤回，完成后照常进缓存。
pub(crate) struct QuietThumbCache {
    entries: HashMap<(PathBuf, u32), PathBuf>,
    /// 最近使用的键在队尾，队首最久未用（LRU 淘汰顺序）。
    order: VecDeque<(PathBuf, u32)>,
    pending: HashSet<(PathBuf, u32)>,
    failed: HashSet<(PathBuf, u32)>,
    /// iCloud 云端占位（本地缩略图未下载）：卡片显示云朵占位而不是失败图标。
    cloud: HashSet<(PathBuf, u32)>,
    /// 系统取消 / 后台暂时取消：清在途后等待用户受控重试，避免渲染循环自激起帧。
    canceled: HashSet<(PathBuf, u32)>,
    /// 可恢复失败（超时/拥塞）独立状态：与永久失败、云端占位分开，受控重试。
    retryable_failed: HashMap<(PathBuf, u32), crate::platform::apple_photos::ThumbErrorKind>,
    /// 待派发队列（键附带平铺下标）：队首先发；换窗时按下标区间整段取消。
    queue: VecDeque<(PathBuf, u32, usize)>,
    /// 当前可见超过 96 上限时的公平等待队列（FIFO 补齐，不插队预取）。
    visible_backlog: VecDeque<(PathBuf, u32, usize)>,
    /// 队列中属于「当前可见」的键：可见段始终位于预取段之前，并按请求顺序 FIFO 派发。
    visible_queued: HashSet<(PathBuf, u32)>,
    /// 上一次可见首行与滚动方向（1 向下，-1 向上）；预取窗口据此选向。
    last_first_row: Option<usize>,
    dir: i8,
    /// iCloud 时间线按像素滚动位置单独观察方向，避免平铺下标顺序与视觉日期不一致。
    timeline_last_scroll: Option<f32>,
    timeline_dir: i8,
    /// 当前图库缓存根（Apple 照片缩略图 / 文件夹视频封面落盘目录）。
    cache_root: PathBuf,
    /// 在途任务 → (请求代际, 取消开关)：切仓库/换库时通知独立工作线程取消。
    in_flight: HashMap<(PathBuf, u32), (u64, Arc<AtomicBool>)>,
    /// 缩略图缓存代际：换库 / 切仓库后旧结果按代际静默丢弃。
    generation: u64,
}

pub(crate) const QUIET_THUMB_CAP: usize = 1500;
/// 同时在后台处理的缩略图数：其余留在 UI 队列，换向后可取消，不积压。
pub(crate) const QUIET_THUMB_INFLIGHT: usize = 8;
/// UI 侧排队上限（约两三屏）：达到后新的预取直接丢弃，等下一帧按新窗口重算。
pub(crate) const QUIET_THUMB_QUEUE_CAP: usize = 240;
/// 可见请求排队上限：即使视口异常放大也不会把整库一次塞进队列。
pub(crate) const QUIET_THUMB_VISIBLE_CAP: usize = 96;
/// 可见等待队列后备上限：超大视口快速滚动时也只保留有界可补齐项。
pub(crate) const QUIET_THUMB_VISIBLE_BACKLOG_CAP: usize = 384;
/// 与网格滚动无关的请求（如预览）用的哨兵下标：换窗时不被取消。
pub(crate) const QUIET_THUMB_PINNED: usize = usize::MAX;

impl QuietThumbCache {
    pub(crate) fn new() -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            pending: HashSet::new(),
            failed: HashSet::new(),
            cloud: HashSet::new(),
            canceled: HashSet::new(),
            retryable_failed: HashMap::new(),
            queue: VecDeque::new(),
            visible_backlog: VecDeque::new(),
            visible_queued: HashSet::new(),
            last_first_row: None,
            dir: 1,
            timeline_last_scroll: None,
            timeline_dir: 1,
            cache_root: PathBuf::new(),
            in_flight: HashMap::new(),
            generation: 0,
        }
    }

    /// 设置当前图库缓存根（打开图库 / 换库时由 AppView 调用）。
    pub(crate) fn set_cache_root(&mut self, cache_root: PathBuf) {
        self.cancel_inflight();
        self.cache_root = cache_root;
        self.failed.clear();
        self.cloud.clear();
        self.canceled.clear();
        self.retryable_failed.clear();
        self.timeline_last_scroll = None;
        self.timeline_dir = 1;
    }

    pub(crate) fn clear(&mut self) {
        for (_, (_, cancel)) in self.in_flight.drain() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.entries.clear();
        self.order.clear();
        self.pending.clear();
        self.failed.clear();
        self.cloud.clear();
        self.canceled.clear();
        self.retryable_failed.clear();
        self.queue.clear();
        self.visible_backlog.clear();
        self.visible_queued.clear();
        self.last_first_row = None;
        self.dir = 1;
        self.timeline_last_scroll = None;
        self.timeline_dir = 1;
        self.generation = self.generation.wrapping_add(1);
    }

    /// 取消全部在途与排队中的缩略图请求：立即释放 UI 侧槽位并推进代际。
    pub(crate) fn cancel_inflight(&mut self) {
        for (_, (_, cancel)) in self.in_flight.drain() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.pending.clear();
        self.queue.clear();
        self.visible_backlog.clear();
        self.visible_queued.clear();
        self.generation = self.generation.wrapping_add(1);
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// 接收后台缩略图结果前校验代际；过期结果静默丢弃且不污染新请求状态。
    pub(crate) fn accept_result(&mut self, source: &Path, px: u32, generation: u64) -> bool {
        if generation != self.generation {
            return false;
        }
        let key = (source.to_path_buf(), px);
        // 只接受真正在途且代次一致的回包：单键取消/清缓存后迟到的结果绝不落地。
        if self
            .in_flight
            .get(&key)
            .is_none_or(|(in_flight_generation, _)| *in_flight_generation != generation)
        {
            return false;
        }
        self.in_flight.remove(&key);
        self.pending.remove(&key);
        true
    }

    /// 只淘汰指定图片的缩略图（文件被替换 / 删除时）。其余图片的缩略图原样保留，
    /// 增量刷新不会因为一张新图而让整屏重新转场闪白。
    pub(crate) fn invalidate_paths(&mut self, paths: &HashSet<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        self.entries.retain(|(path, _), _| !paths.contains(path));
        self.order.retain(|(path, _)| !paths.contains(path));
        self.queue.retain(|(path, _, _)| !paths.contains(path));
        self.visible_backlog.retain(|(path, _, _)| !paths.contains(path));
        self.visible_queued.retain(|(path, _)| !paths.contains(path));
        self.failed.retain(|(path, _)| !paths.contains(path));
        self.cloud.retain(|(path, _)| !paths.contains(path));
        self.canceled.retain(|(path, _)| !paths.contains(path));
        self.retryable_failed.retain(|(path, _), _| !paths.contains(path));
    }

    pub(crate) fn get(&mut self, key: &(PathBuf, u32)) -> Option<PathBuf> {
        let hit = self.entries.get(key).cloned()?;
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            if let Some(entry) = self.order.remove(pos) {
                self.order.push_back(entry);
            }
        }
        Some(hit)
    }

    pub(crate) fn failed(&self, key: &(PathBuf, u32)) -> bool {
        self.failed.contains(key)
    }

    /// 失败/取消分类：永久失败、可恢复超时/拥塞或系统取消分开记录；云端占位单独返回。
    pub(crate) fn failure_kind(
        &self,
        key: &(PathBuf, u32),
    ) -> Option<crate::platform::apple_photos::ThumbErrorKind> {
        if let Some(kind) = self.retryable_failed.get(key) {
            return Some(*kind);
        }
        if self.failed.contains(key) {
            return Some(crate::platform::apple_photos::ThumbErrorKind::Permanent);
        }
        if self.canceled.contains(key) {
            return Some(crate::platform::apple_photos::ThumbErrorKind::Canceled);
        }
        None
    }

    pub(crate) fn cloud(&self, key: &(PathBuf, u32)) -> bool {
        self.cloud.contains(key)
    }

    pub(crate) fn canceled(&self, key: &(PathBuf, u32)) -> bool {
        self.canceled.contains(key)
    }

    pub(crate) fn insert(&mut self, key: (PathBuf, u32), path: PathBuf) {
        self.pending.remove(&key);
        self.failed.remove(&key);
        self.cloud.remove(&key);
        self.canceled.remove(&key);
        self.retryable_failed.remove(&key);
        if self.entries.insert(key.clone(), path).is_some() {
            if let Some(pos) = self.order.iter().position(|k| k == &key) {
                self.order.remove(pos);
            }
        }
        self.order.push_back(key);
        // LRU 只淘汰最久未用的一张，绝不整表清零（滚动不会再闪白）。
        while self.entries.len() > QUIET_THUMB_CAP {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            self.entries.remove(&oldest);
        }
    }

    fn drop_queued_key(&mut self, key: &(PathBuf, u32)) {
        self.queue.retain(|(source, px, _)| source != &key.0 || *px != key.1);
        self.visible_backlog
            .retain(|(source, px, _)| source != &key.0 || *px != key.1);
        self.visible_queued.remove(key);
    }

    pub(crate) fn mark_failed(&mut self, key: (PathBuf, u32)) {
        self.pending.remove(&key);
        self.cloud.remove(&key);
        self.canceled.remove(&key);
        self.retryable_failed.remove(&key);
        self.drop_queued_key(&key);
        self.failed.insert(key);
    }

    pub(crate) fn mark_cloud(&mut self, key: (PathBuf, u32)) {
        self.pending.remove(&key);
        self.failed.remove(&key);
        self.canceled.remove(&key);
        self.retryable_failed.remove(&key);
        self.drop_queued_key(&key);
        self.cloud.insert(key);
    }

    /// 超时/拥塞等可恢复失败：独立记录，不冒充云端/永久失败，等待受控重试。
    pub(crate) fn mark_retryable_failure(
        &mut self,
        key: (PathBuf, u32),
        kind: crate::platform::apple_photos::ThumbErrorKind,
    ) {
        self.pending.remove(&key);
        self.failed.remove(&key);
        self.cloud.remove(&key);
        self.canceled.remove(&key);
        self.drop_queued_key(&key);
        self.retryable_failed.insert(key, kind);
    }

    /// 系统取消 / 后台暂时拒绝：清同键在途与排队，记为待受控重试，不自动重发。
    pub(crate) fn mark_canceled(&mut self, key: (PathBuf, u32)) {
        if let Some((_, cancel)) = self.in_flight.remove(&key) {
            cancel.store(true, Ordering::Relaxed);
        }
        self.pending.remove(&key);
        self.drop_queued_key(&key);
        self.failed.remove(&key);
        self.cloud.remove(&key);
        self.retryable_failed.remove(&key);
        self.canceled.insert(key);
    }

    pub(crate) fn has_entry(&self, key: &(PathBuf, u32)) -> bool {
        self.entries.contains_key(key)
    }

    pub(crate) fn pending(&self, key: &(PathBuf, u32)) -> bool {
        self.pending.contains(key)
    }

    pub(crate) fn pending_or_queued(&self, key: &(PathBuf, u32)) -> bool {
        self.pending.contains(key)
            || self
                .queue
                .iter()
                .any(|(source, px, _)| source == &key.0 && *px == key.1)
            || self
                .visible_backlog
                .iter()
                .any(|(source, px, _)| source == &key.0 && *px == key.1)
    }

    /// 按需预览已成功落盘：只为缺失的小图尺寸派发后台派生任务。
    /// 已有缩略图条目原样保留；不把高清预览路径当小图缓存。
    pub(crate) fn request_derived_thumb(
        &mut self,
        key: &(PathBuf, u32),
        flat_ix: usize,
        bg: &crate::bg::Bg,
    ) -> bool {
        self.request_derived_thumb_inner(key, flat_ix, bg, true)
    }

    /// 自动派生（当前屏已有成功预览时回填小图）：尊重该尺寸已有的成功、在途、
    /// 失败与取消终态，不反复重排失败 / 取消尺寸；云端占位允许由本地已落盘预览
    /// 转为一次本地派生（清除 cloud），其随后失败会命中终态而不循环。
    pub(crate) fn request_derived_thumb_auto(
        &mut self,
        key: &(PathBuf, u32),
        flat_ix: usize,
        bg: &crate::bg::Bg,
    ) -> bool {
        self.request_derived_thumb_inner(key, flat_ix, bg, false)
    }

    fn request_derived_thumb_inner(
        &mut self,
        key: &(PathBuf, u32),
        flat_ix: usize,
        bg: &crate::bg::Bg,
        allow_retry: bool,
    ) -> bool {
        if self.entries.contains_key(key) || self.pending.contains(key) {
            return false;
        }
        if self
            .queue
            .iter()
            .any(|(source, px, _)| source == &key.0 && *px == key.1)
        {
            return false;
        }
        if !allow_retry
            && (self.failed.contains(key)
                || self.canceled.contains(key)
                || self.retryable_failed.contains_key(key))
        {
            return false;
        }
        if allow_retry {
            self.failed.remove(key);
            self.canceled.remove(key);
            self.retryable_failed.remove(key);
        }
        // 云端占位说明本地原始缩略图不可取；已有本地高清预览可直接派生补回。
        self.cloud.remove(key);
        self.request(key, flat_ix, bg, QuietThumbPriority::Visible);
        true
    }

    /// 用户显式刷新 / 重试：清除云端、取消与可恢复失败占位，允许下次请求重新尝试本地缩略图。
    pub(crate) fn clear_cloud(&mut self) {
        self.cloud.clear();
        self.canceled.clear();
        self.retryable_failed.clear();
    }

    /// 当前内存中已就绪的 Apple 缩略图条目数（devtools 状态观测用）。
    pub(crate) fn apple_thumb_entries(&self) -> usize {
        self.entries
            .keys()
            .filter(|(path, _)| crate::platform::apple_photos::source_local_id(path).is_some())
            .count()
    }

    /// 只清理 Apple 照片源的失败/云端/取消/可恢复状态（重入/刷新/重扫/权限变化）。
    pub(crate) fn clear_apple_failures(&mut self) {
        let is_apple = |path: &PathBuf| {
            crate::platform::apple_photos::source_local_id(path).is_some()
        };
        self.failed.retain(|(path, _)| !is_apple(path));
        self.cloud.retain(|(path, _)| !is_apple(path));
        self.canceled.retain(|(path, _)| !is_apple(path));
        self.retryable_failed.retain(|(path, _), _| !is_apple(path));
        self.queue.retain(|(path, _, _)| !is_apple(path));
        self.visible_backlog.retain(|(path, _, _)| !is_apple(path));
        self.visible_queued.retain(|(path, _)| !is_apple(path));
    }

    /// 观察当前可见首行，返回滚动方向；位置不变（停住）时沿用上次方向。
    pub(crate) fn observe_visible(&mut self, first_row: usize) -> i8 {
        match self.last_first_row {
            Some(prev) if first_row > prev => self.dir = 1,
            Some(prev) if first_row < prev => self.dir = -1,
            _ => {}
        }
        self.last_first_row = Some(first_row);
        self.dir
    }

    /// 与滚动窗口无关的请求（预览）：优先派发，且不被换窗取消。
    pub(crate) fn request_pinned(&mut self, key: &(PathBuf, u32), bg: &crate::bg::Bg) {
        self.request(key, QUIET_THUMB_PINNED, bg, QuietThumbPriority::Visible);
    }

    /// 取图：SVG 交给 GPUI 直接栅格化，其余走核心生成/读取的静态缩略图。
    /// `px` 为请求边长（卡片 512、列表 256）；`flat_ix` 为平铺下标（预取换窗用）。
    /// `eagle` 为真时，SVG 原图也必须在最终读取前复用核心可见性/合法普通主文件校验。
    pub(crate) fn thumb(
        &mut self,
        image: &QuietImage,
        flat_ix: usize,
        root: &std::path::Path,
        bg: &crate::bg::Bg,
        px: u32,
        eagle: bool,
    ) -> Option<PathBuf> {
        let abs = image.thumb_source(root);
        let key = (abs.clone(), px);
        if !image.is_apple_photo() && image.ext() == "svg" {
            if !eagle {
                return Some(abs);
            }
            if let Some(path) = self.get(&key) {
                return Some(path);
            }
            if self.failed.contains(&key) || self.cloud.contains(&key) || self.canceled.contains(&key) {
                return None;
            }
            return match crate::state::external_search::validate_quiet_original(
                ExternalRepoKind::Eagle,
                root,
                &image.rel,
                abs,
            ) {
                Ok(path) => {
                    self.insert(key, path.clone());
                    Some(path)
                }
                Err(_) => {
                    self.mark_failed(key);
                    None
                }
            };
        }
        if let Some(path) = self.get(&key) {
            return Some(path);
        }
        if self.cloud.contains(&key) || self.canceled.contains(&key) {
            return None;
        }
        self.request(&key, flat_ix, bg, QuietThumbPriority::Visible);
        None
    }
}

mod apple;
pub(crate) use apple::apple_limited_hint_visible;
mod apple_footer;
mod apple_header;
mod apple_header_controls;
mod apple_header_layout;
mod apple_header_menus;
mod apple_placeholder;
pub(crate) use apple_placeholder::{AppleLocalAction, apple_card_action_for_state, apple_placeholder_state};
mod apple_timeline_rows;
mod thumb_queue;
mod brand_icons;
mod cards;
mod gallery;
mod layout;
mod offline;
mod state;
pub(crate) use offline::{OfflinePreservePlan, offline_preserve_plan};
mod thumb_apply;
pub(crate) use layout::{
    QUIET_CARD_GAP, QUIET_LIST_ROW_H, build_quiet_masonry, build_quiet_rows,
    quiet_layout_metrics, quiet_row_tile_h, QuietCardPos,
};
#[cfg(test)]
pub(crate) use layout::{quiet_card_h, QuietMasonry};

fn quiet_center_state(
    header_h: f32,
    icon: IconName,
    title: &str,
    hint: &str,
    p: &crate::palette::Palette,
    action: Option<AnyElement>,
) -> Div {
    let warning = matches!(icon, IconName::TriangleAlert);
    let glyph = crate::ui::empty_state::empty_page_glyph(icon, warning, p);
    div().relative().flex_1().min_h(px(0.)).w_full().child(
        crate::ui::empty_state::empty_page_state(
            p,
            header_h,
            glyph,
            title.to_string(),
            hint.to_string(),
            p.text_secondary,
            action,
        ),
    )
}

/// 侧栏河马图标的转正进度：选中态恒为 1；否则取悬停补间（0..=1）。
pub(crate) fn quiet_icon_upright(selected: bool, hover_progress: f32) -> f32 {
    if selected {
        1.0
    } else {
        hover_progress.clamp(0.0, 1.0)
    }
}

/// 外部仓库图标色：自定义颜色优先；Obsidian 默认淡紫，本机文件夹默认暖琥珀，
/// Quiet 保持既有石板灰/自定义色。
pub(crate) fn external_repo_color(
    kind: ExternalRepoKind,
    custom: Option<&str>,
    id: &str,
) -> Hsla {
    match kind {
        ExternalRepoKind::Quiet => crate::palette::folder_tint(custom, id),
        ExternalRepoKind::Obsidian => custom
            .map(crate::palette::hex_to_hsla)
            .unwrap_or_else(|| crate::palette::hex_to_hsla("#8B5CF6")),
        ExternalRepoKind::Folder => custom
            .map(crate::palette::hex_to_hsla)
            .unwrap_or_else(|| crate::palette::hex_to_hsla("#F59E0B")),
        ExternalRepoKind::Logseq | ExternalRepoKind::SiYuan
        | ExternalRepoKind::Screenshots | ExternalRepoKind::Telegram => custom
            .map(crate::palette::hex_to_hsla)
            .unwrap_or_else(|| crate::palette::hex_to_hsla(crate::ui::quiet_modal::preset_tint_hex(kind))),
        ExternalRepoKind::ApplePhotos => custom
            .map(crate::palette::hex_to_hsla)
            .unwrap_or_else(|| crate::palette::hex_to_hsla("#64748B")),
        ExternalRepoKind::Eagle => custom
            .map(crate::palette::hex_to_hsla)
            .unwrap_or_else(|| crate::palette::hex_to_hsla("#0EA5E9")),
    }
}

/// 外部仓库对应的共享图标：Quiet 河马（保持歪头/转正动效）、Obsidian 晶石、Eagle 鹰头、
/// iCloud 苹果，以及四类本地预设和本机文件夹各自可辨认的线稿图标。
pub(crate) fn external_repo_icon(
    kind: ExternalRepoKind,
    size: f32,
    color: Hsla,
    upright: f32,
    is_dark: bool,
) -> AnyElement {
    match kind {
        ExternalRepoKind::Quiet => quiet_row_icon_el(size, color, upright).into_any_element(),
        ExternalRepoKind::Obsidian => obsidian_icon(size, color).into_any_element(),
        ExternalRepoKind::ApplePhotos => {
            let _ = is_dark;
            crate::ui::apple_icon::apple_icon(size, color).into_any_element()
        }
        ExternalRepoKind::Eagle => eagle_icon(size, color).into_any_element(),
        ExternalRepoKind::Folder => icon_el(IconName::Folder, size, color).into_any_element(),
        ExternalRepoKind::Logseq => brand_icons::logseq_icon(size, color),
        ExternalRepoKind::SiYuan => brand_icons::siyuan_icon(size, color),
        ExternalRepoKind::Screenshots => icon_el(IconName::FileImage, size, color).into_any_element(),
        ExternalRepoKind::Telegram => icon_el(IconName::Send, size, color).into_any_element(),
    }
}

mod filter;
mod refresh;
pub(crate) use refresh::quiet_refresh_button;
pub(crate) use filter::QuietItemOwner;
pub(crate) mod apple_timeline;
pub(crate) use apple_timeline::{
    AppleDateGroup, AppleDateKey, AppleDateMode, AppleLayoutMode, AppleLayoutParams,
    AppleMediaFilter, AppleScrollAnchor, AppleTimelineLayout, AppleTimelineStore, APPLE_TIMELINE_PAGE_SIZE,
    utc_ymd_from_ms,
};

/// 外部仓库展示名：iCloud 照片源统一显示「iCloud 照片」，不沿用旧配置里的 Apple 字样。
pub(crate) fn external_repo_display_name(kind: ExternalRepoKind, name: &str) -> String {
    if kind == ExternalRepoKind::ApplePhotos {
        crate::i18n::t("iCloud 照片").to_string()
    } else {
        name.to_string()
    }
}

pub(crate) fn quiet_repo_display_name(repo: &QuietRepo) -> String {
    external_repo_display_name(repo.kind, &repo.name)
}

#[cfg(test)]
#[path = "../../../tests/unit/ui_quiet_gallery_view_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "../../../tests/unit/ui_apple_icon_tests.rs"]
mod apple_icon_tests;
