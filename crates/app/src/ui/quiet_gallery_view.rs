//! Quiet 图库视图：只读浏览已导入 Quiet 仓库里的图片，常规图库式平铺网格；
//! 点图看单图灯箱，单张导入图库。
//!
//! 扫描与增量缓存都在 `fullfold_core::quiet_gallery` 与后台线程完成；
//! 这里只负责排版、缩略图请求与交互。不做轮询：进入仓库与手动刷新触发扫描。
//! 按文档归属的分组代码与测试保留（`build_quiet_rows` 等），当前入口不再使用。

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use fullfold_core::quiet_gallery::{QuietGallery, QuietImage};

use crate::api::FolderId;
use crate::bg::Job;
use crate::palette::{alpha_mul, inner_border_radius};
use crate::ui::metrics;
use crate::ui::skeleton;
use crate::ui::widgets::*;
use crate::{AppSpace, AppView, ContextMenu, ContextMenuKind, NavSel, ViewMode, GRID_PAD_X};
use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::Scrollbar;
use gpui_kit::component::v_virtual_list;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

/// 卡片列间距（与图库网格一致）。
const QUIET_CARD_GAP: f32 = GRID_GAP;
/// 列表模式行高（与图库列表一致）。
const QUIET_LIST_ROW_H: f32 = 48.0;
/// 按文档分组暂不启用（组头行高），保留以备后续。
const QUIET_GROUP_H: f32 = 58.0;

use crate::GRID_GAP;

/// Quiet 视图布局映射：与图库同一套计算（列数按可用宽度与密度目标宽求整，夹在 2..=9；
/// 列表模式单列全宽）。返回（模式, 列数, 瓦片宽）；模式 0=瀑布流 1=行 2=列表。
pub(crate) fn quiet_layout_metrics(content_w: f32, mode: u8, tile_scale: f32) -> (u8, usize, f32) {
    let avail = (content_w - GRID_PAD_X * 2.0).max(160.0);
    let gap = QUIET_CARD_GAP;
    let target = tile_scale.clamp(140.0, 360.0);
    let cols = if mode >= 2 {
        1
    } else {
        let ideal = ((avail + gap) / (target + gap)).round() as usize;
        let max_by_min_w = ((avail + gap) / (135.0 + gap)).floor().max(1.0) as usize;
        ideal.min(max_by_min_w).clamp(2, 9)
    };
    let tile_w = if mode >= 2 {
        avail
    } else {
        ((avail - gap * (cols as f32 - 1.0)) / cols as f32).max(110.0)
    };
    (mode, cols, tile_w)
}

/// 行模式瓦片高度（与图库行模式一致）。
fn quiet_row_tile_h(tile_scale: f32) -> f32 {
    (tile_scale * 0.84).clamp(130.0, 260.0).round()
}

/// 已导入侧栏的 Quiet 仓库（只读图库来源）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QuietRepo {
    /// 稳定 id：库根路径的规范化写法（Windows 小写、`/` 分隔）。
    pub id: String,
    /// 显示名（quiet 库名；同名视为同一仓库）。
    pub name: String,
    /// 库根路径（原样保留，供展示与启动校验）。
    pub path: String,
    /// 目录当前是否存在（启动 / 导入 / 扫描后校验；失效行可右键移除）。
    pub available: bool,
}

/// 仓库 id：路径规范化（能 canonicalize 就取真实路径；剥掉 Windows verbatim 前缀；
/// Windows 统一小写），保证同一库无论从设置还是 quiet CLI 进来都得到同一个 id。
pub(crate) fn quiet_repo_id(path: &str) -> String {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
    let mut text = canonical.to_string_lossy().replace('\\', "/");
    // `canonicalize` 在 Windows 上返回 `//?/C:/…`（UNC 为 `//?/UNC/server/share`）。
    if let Some(rest) = text.strip_prefix("//?/UNC/") {
        text = format!("//{rest}");
    } else if let Some(rest) = text.strip_prefix("//?/") {
        text = rest.to_string();
    }
    if cfg!(windows) {
        text = text.to_ascii_lowercase();
    }
    text
}

/// 库根目录是否可用（一次 `is_dir`，不做递归探测）。
pub(crate) fn quiet_repo_available(path: &str) -> bool {
    Path::new(path.trim()).is_dir()
}

/// 追加仓库：路径相同或同名视为已存在，返回（下标, 是否新增）。
pub(crate) fn push_quiet_repo(
    repos: &mut Vec<QuietRepo>,
    name: &str,
    path: &str,
) -> (usize, bool) {
    let path = path.trim().to_string();
    let mut name = name.trim().to_string();
    if name.is_empty() {
        name = Path::new(&path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Quiet".to_string());
    }
    let id = quiet_repo_id(&path);
    if let Some(ix) = repos.iter().position(|r| r.id == id || r.name == name) {
        return (ix, false);
    }
    repos.push(QuietRepo {
        available: quiet_repo_available(&path),
        id,
        name,
        path,
    });
    (repos.len() - 1, true)
}

/// 每个仓库独立的增量索引缓存文件名（可随时删除重建）。
pub(crate) fn quiet_repo_cache_name(repo_id: &str) -> String {
    let digest = fullfold_core::quiet_gallery::thumbnail_key(Path::new(repo_id));
    format!("quiet-gallery-{}.json", &digest[..16])
}

/// 平铺网格行：`start` 为该行第一张图片在 `quiet_flat` 里的下标。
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

/// Quiet 图库入口的加载阶段；`Hidden` 表示入口整个不出现。
#[derive(Clone, Default)]
pub(crate) enum QuietGalleryPhase {
    #[default]
    Hidden,
    Loading,
    Ready(QuietGallery),
    Error(String),
}

impl QuietGalleryPhase {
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

/// Quiet 图片缩略图缓存：键是（绝对路径, px）。路径型缓存可随时重取，条目超限整体清空。
///
/// 请求先进 UI 侧有界队列再按序派发给后台：快速滚动时只保留最新方向窗口内的排队项，
/// 离开窗口的直接丢弃；已派发的少量在途任务无法撤回，完成后照常进缓存。
pub(crate) struct QuietThumbCache {
    entries: HashMap<(PathBuf, u32), PathBuf>,
    pending: HashSet<(PathBuf, u32)>,
    failed: HashSet<(PathBuf, u32)>,
    /// 待派发队列（键附带平铺下标）：队首先发；换窗时按下标区间整段取消。
    queue: VecDeque<(PathBuf, u32, usize)>,
    /// 上一次可见首行与滚动方向（1 向下，-1 向上）；预取窗口据此选向。
    last_first_row: Option<usize>,
    dir: i8,
}

const QUIET_THUMB_CAP: usize = 1500;
/// 同时在后台处理的缩略图数：其余留在 UI 队列，换向后可取消，不积压。
const QUIET_THUMB_INFLIGHT: usize = 8;
/// UI 侧排队上限（约两三屏）：达到后新的预取直接丢弃，等下一帧按新窗口重算。
const QUIET_THUMB_QUEUE_CAP: usize = 240;
/// 与网格滚动无关的请求（如灯箱预览）用的哨兵下标：换窗时不被取消。
const QUIET_THUMB_PINNED: usize = usize::MAX;

impl QuietThumbCache {
    pub(crate) fn new() -> Self {
        Self {
            entries: HashMap::new(),
            pending: HashSet::new(),
            failed: HashSet::new(),
            queue: VecDeque::new(),
            last_first_row: None,
            dir: 1,
        }
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.pending.clear();
        self.failed.clear();
        self.queue.clear();
        self.last_first_row = None;
        self.dir = 1;
    }

    pub(crate) fn get(&mut self, key: &(PathBuf, u32)) -> Option<PathBuf> {
        self.entries.get(key).cloned()
    }

    pub(crate) fn failed(&self, key: &(PathBuf, u32)) -> bool {
        self.failed.contains(key)
    }

    pub(crate) fn insert(&mut self, key: (PathBuf, u32), path: PathBuf) {
        if self.entries.len() >= QUIET_THUMB_CAP {
            self.entries.clear();
        }
        self.pending.remove(&key);
        self.entries.insert(key, path);
    }

    pub(crate) fn mark_failed(&mut self, key: (PathBuf, u32)) {
        self.pending.remove(&key);
        self.failed.insert(key);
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

    /// 取消平铺下标落在窗口外的排队请求（在途任务与固定请求不受影响）。
    pub(crate) fn cancel_outside(&mut self, from: usize, to: usize) {
        if !self.queue.is_empty() {
            self.queue
                .retain(|(_, _, ix)| *ix == QUIET_THUMB_PINNED || (*ix >= from && *ix < to));
        }
    }

    /// 请求缩略图：可见行插队首、预取排队尾；有空闲后台槽位就立即派发。
    pub(crate) fn request(
        &mut self,
        key: &(PathBuf, u32),
        flat_ix: usize,
        bg: &crate::bg::Bg,
        priority: QuietThumbPriority,
    ) {
        if self.entries.contains_key(key) || self.failed.contains(key) || self.pending.contains(key)
        {
            return;
        }
        if let Some(slot) = self.queue.iter().position(|(k, _, _)| k == &key.0) {
            self.queue[slot].2 = flat_ix;
            if priority == QuietThumbPriority::Visible && slot > 0 {
                let entry = self.queue.remove(slot).expect("刚定位到的排队项");
                self.queue.push_front(entry);
            }
            return;
        }
        if priority == QuietThumbPriority::Prefetch && self.queue.len() >= QUIET_THUMB_QUEUE_CAP {
            return;
        }
        match priority {
            QuietThumbPriority::Visible => self.queue.push_front((key.0.clone(), key.1, flat_ix)),
            QuietThumbPriority::Prefetch => self.queue.push_back((key.0.clone(), key.1, flat_ix)),
        }
        self.pump(bg);
    }

    /// 把排队请求填满空闲后台槽位；每批结果回来（`apply_quiet_thumb`）后再泵下一批。
    pub(crate) fn pump(&mut self, bg: &crate::bg::Bg) {
        while self.pending.len() < QUIET_THUMB_INFLIGHT {
            let Some((source, px, _)) = self.queue.pop_front() else {
                break;
            };
            let key = (source, px);
            if self.pending.contains(&key)
                || self.entries.contains_key(&key)
                || self.failed.contains(&key)
            {
                continue;
            }
            self.pending.insert(key.clone());
            bg.send(Job::QuietThumb {
                source: key.0,
                px: key.1,
            });
        }
    }

    /// 与滚动窗口无关的请求（灯箱预览）：优先派发，且不被换窗取消。
    pub(crate) fn request_pinned(&mut self, key: &(PathBuf, u32), bg: &crate::bg::Bg) {
        self.request(key, QUIET_THUMB_PINNED, bg, QuietThumbPriority::Visible);
    }

    /// 取图：SVG 交给 GPUI 直接栅格化，其余走核心生成/读取的静态缩略图。
    /// `px` 为请求边长（卡片 512、列表 256）；`flat_ix` 为平铺下标（预取换窗用）。
    pub(crate) fn thumb(
        &mut self,
        image: &QuietImage,
        flat_ix: usize,
        root: &std::path::Path,
        bg: &crate::bg::Bg,
        px: u32,
    ) -> Option<PathBuf> {
        let abs = image.abs_path(root);
        if image.ext() == "svg" {
            return Some(abs);
        }
        let key = (abs, px);
        if let Some(path) = self.get(&key) {
            return Some(path);
        }
        self.request(&key, flat_ix, bg, QuietThumbPriority::Visible);
        None
    }
}

/// 按文档分组暂不启用，保留以备后续（当前视图使用 [`QuietFlatRow`] 平铺）。
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QuietRow {
    GroupHeader { group: usize },
    Cards { group: usize, start: usize },
}

/// 按文档分组暂不启用，保留以备后续：按列数把分组展开成虚拟列表行。
#[allow(dead_code)]
pub(crate) fn build_quiet_rows(gallery: &QuietGallery, cols: usize) -> Vec<QuietRow> {
    let cols = cols.max(1);
    let mut rows = Vec::new();
    let push_group = |group: usize, count: usize, rows: &mut Vec<QuietRow>| {
        if count == 0 {
            return;
        }
        rows.push(QuietRow::GroupHeader { group });
        let mut start = 0;
        while start < count {
            rows.push(QuietRow::Cards { group, start });
            start += cols;
        }
    };
    for (ix, doc) in gallery.groups.iter().enumerate() {
        push_group(ix, doc.images.len(), &mut rows);
    }
    push_group(gallery.groups.len(), gallery.uncategorized.len(), &mut rows);
    rows
}

impl AppView {
    pub(crate) fn quiet_gallery_active(&self) -> bool {
        self.space == AppSpace::Gallery && matches!(self.nav, NavSel::QuietRepo(_))
    }

    /// 当前导航指向的仓库（不在 Quiet 仓库视图或仓库已被移除时为 None）。
    pub(crate) fn active_quiet_repo(&self) -> Option<&QuietRepo> {
        let NavSel::QuietRepo(id) = &self.nav else {
            return None;
        };
        self.quiet_repos.iter().find(|repo| &repo.id == id)
    }

    /// 进入某个仓库 / 手动刷新后走这里：后台增量扫描该仓库（只读，缓存可随时重建）。
    ///
    /// 结果只落到发起请求的仓库：用户切走后返回的旧结果由调用方丢弃。
    pub(crate) fn request_quiet_repo_scan(&mut self, repo_id: &str) {
        let Some(repo) = self
            .quiet_repos
            .iter()
            .find(|repo| repo.id == repo_id)
            .cloned()
        else {
            self.quiet_gallery = QuietGalleryPhase::Hidden;
            self.quiet_gallery_root = None;
            self.quiet_gallery_pending = false;
            self.quiet_loaded_repo = None;
            self.quiet_flat = Rc::new(Vec::new());
            return;
        };
        if self.lib.is_none() || self.is_fake {
            self.quiet_gallery = QuietGalleryPhase::Hidden;
            self.quiet_gallery_root = None;
            self.quiet_gallery_pending = false;
            return;
        }
        // 同一仓库已有结果时保留画面（刷新不闪空态）；切换仓库先回到加载态。
        if self.quiet_loaded_repo.as_deref() != Some(repo_id)
            || !matches!(self.quiet_gallery, QuietGalleryPhase::Ready(_))
        {
            self.quiet_gallery = QuietGalleryPhase::Loading;
        }
        self.quiet_gallery_pending = true;
        self.quiet_loaded_repo = Some(repo_id.to_string());
        self.quiet_scan_progress = None;
        let Some(lib) = &self.lib else {
            return;
        };
        let cache = fullfold_core::meta_dir(&lib.root)
            .join("cache")
            .join(quiet_repo_cache_name(repo_id));
        // 同一时刻只保留一条扫描：新请求先取消还在跑的旧任务。
        self.quiet_cancel_auto = false;
        self.cancel_quiet_scan();
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.quiet_scan_cancel = Some((repo_id.to_string(), cancel.clone()));
        self.bg.send(Job::QuietGalleryScan {
            repo_id: repo_id.to_string(),
            root: PathBuf::from(&repo.path),
            cache,
            cancel,
        });
    }

    /// 取消正在进行（或排队中）的 Quiet 扫描；已完成的画面保留。
    pub(crate) fn cancel_quiet_scan(&mut self) {
        if let Some((_, flag)) = self.quiet_scan_cancel.take() {
            flag.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        self.quiet_scan_progress = None;
    }

    /// 平铺顺序图片 → 所属文档（rel → 文档相对路径），只读信息栏与灯箱菜单用。
    pub(crate) fn rebuild_quiet_owners(&mut self, gallery: &QuietGallery) {
        let mut owners = HashMap::new();
        for group in &gallery.groups {
            for image in &group.images {
                owners
                    .entry(image.rel.clone())
                    .or_insert_with(|| group.doc_rel.clone());
            }
        }
        self.quiet_owners = owners;
    }

    /// 扫描结果落地：重建平铺模型、复位滚动，侧栏计数与失联态随之更新。
    pub(crate) fn apply_quiet_gallery_scan(
        &mut self,
        repo_id: String,
        result: std::result::Result<crate::bg::QuietGalleryOutcome, String>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 用户已切到别的仓库：旧结果直接丢弃，避免串库。
        if self.quiet_loaded_repo.as_deref() != Some(repo_id.as_str()) {
            return;
        }
        self.quiet_gallery_pending = false;
        self.quiet_scan_cancel = None;
        self.quiet_scan_progress = None;
        match result {
            Ok(outcome) => {
                if let Some(repo) = self.quiet_repos.iter_mut().find(|r| r.id == repo_id) {
                    repo.available = true;
                }
                self.quiet_repo_counts
                    .insert(repo_id.clone(), outcome.gallery.total_images);
                self.quiet_gallery_root = Some(outcome.root);
                self.quiet_flat = Rc::new(flatten_quiet_images(&outcome.gallery));
                self.rebuild_quiet_owners(&outcome.gallery);
                self.quiet_gallery = QuietGalleryPhase::Ready(outcome.gallery);
                self.quiet_scan_ms = outcome.scan_ms;
                self.quiet_cache_used = outcome.cache_used;
                // 每次扫描落地都清一次缩略图缓存：Quiet 侧图片被替换后手动刷新能立即生效
                //（缓存键不带 mtime，靠清理避免同会话显示旧图）。
                self.quiet_thumbs.clear();
                self.quiet_epoch += 1;
                self.quiet_layout_key = (0, 0, self.quiet_epoch, 0);
                self.quiet_scroll.set_offset(point(px(0.), px(0.)));
            }
            Err(message) => {
                // 目录被移动/删除：侧栏行转为失联态，可右键移除引用。
                if let Some(repo) = self.quiet_repos.iter_mut().find(|r| r.id == repo_id) {
                    repo.available = quiet_repo_available(&repo.path);
                }
                self.quiet_gallery_root = None;
                self.quiet_flat = Rc::new(Vec::new());
                self.quiet_gallery = QuietGalleryPhase::Error(message);
                self.quiet_epoch += 1;
                self.quiet_layout_key = (0, 0, self.quiet_epoch, 0);
            }
        }
        cx.notify();
    }

    /// 缩略图到达 / 失败后重绘，并把排队请求补进空出的后台槽位。
    pub(crate) fn apply_quiet_thumb(
        &mut self,
        source: PathBuf,
        px: u32,
        path: std::result::Result<PathBuf, String>,
        cx: &mut Context<Self>,
    ) {
        match path {
            Ok(p) => self.quiet_thumbs.insert((source, px), p),
            Err(_) => self.quiet_thumbs.mark_failed((source, px)),
        }
        self.quiet_thumbs.pump(&self.bg);
        cx.notify();
    }

    /// 「导入到图库」：走既有外部文件导入管线；`None` 目标 = 收件箱。
    pub(crate) fn import_quiet_image(
        &mut self,
        abs: PathBuf,
        folder: Option<FolderId>,
        cx: &mut Context<Self>,
    ) {
        if self.lib.is_none() {
            return;
        }
        self.start_import_into(vec![crate::api::ImportSource::Paths(vec![abs])], folder);
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 按文档分组暂不启用，保留以备后续。
    #[allow(dead_code)]
    fn quiet_group_len(&self, group: usize) -> usize {
        let QuietGalleryPhase::Ready(g) = &self.quiet_gallery else {
            return 0;
        };
        if group < g.groups.len() {
            g.groups[group].images.len()
        } else {
            g.uncategorized.len()
        }
    }

    /// 按文档分组暂不启用，保留以备后续。
    #[allow(dead_code)]
    fn quiet_rows_for(&self, cols: usize) -> Vec<QuietRow> {
        let QuietGalleryPhase::Ready(gallery) = &self.quiet_gallery else {
            return Vec::new();
        };
        build_quiet_rows(gallery, cols)
    }

    fn sync_quiet_layout(&mut self) {
        let mode = match self.view_mode {
            ViewMode::Waterfall => 0u8,
            ViewMode::Rows => 1u8,
            ViewMode::List => 2u8,
        };
        let (_, cols, tile_w) = quiet_layout_metrics(self.content_w, mode, self.tile_scale);
        let key = (mode, cols, self.quiet_epoch, (tile_w * 2.0) as u32);
        if self.quiet_layout_key == key {
            return;
        }
        self.quiet_layout_key = key;
        let total = self.quiet_flat.len();
        let rows: Vec<QuietFlatRow> = if mode >= 2 {
            (0..total).map(|i| QuietFlatRow { start: i }).collect()
        } else {
            build_flat_rows(total, cols)
        };
        let sizes: Vec<Size<Pixels>> = match mode {
            2 => rows
                .iter()
                .map(|_| size(px(self.content_w), px(QUIET_LIST_ROW_H)))
                .collect(),
            1 => {
                let row_h = quiet_row_tile_h(self.tile_scale);
                rows.iter()
                    .map(|_| size(px(self.content_w), px(row_h + QUIET_CARD_GAP)))
                    .collect()
            }
            _ => rows
                .iter()
                .map(|_| size(px(self.content_w), px(tile_w + QUIET_CARD_GAP)))
                .collect(),
        };
        self.quiet_rows = Rc::new(rows);
        self.quiet_sizes = Rc::new(sizes);
    }

    pub(crate) fn render_quiet_gallery(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        self.sync_quiet_layout();
        let toolbar = self.render_toolbar(window, cx);

        let mut area = v_flex()
            .relative()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .h_full()
            .bg(p.canvas)
            .overflow_hidden();

        let header = self.render_quiet_header(cx);
        let mut body = v_flex()
            .flex_1()
            .min_h(px(0.))
            .pt(px(52.))
            .child(header);

        match &self.quiet_gallery {
            QuietGalleryPhase::Hidden => {
                body = body.child(quiet_center_state(
                    IconName::FolderSearch,
                    "没有可用的 Quiet 仓库",
                    "点侧栏「文件夹」右侧的 +，选择「导入 Quiet 仓库…」。",
                    &p,
                ));
            }
            QuietGalleryPhase::Loading => {
                let hint = match self.quiet_scan_progress {
                    Some(progress) if progress.phase == fullfold_core::quiet_gallery::ScanPhase::Walking => {
                        format!("正在遍历文件 · 已发现 {} 张图片", progress.images)
                    }
                    Some(progress) if progress.phase == fullfold_core::quiet_gallery::ScanPhase::ParsingDocs => {
                        format!(
                            "正在解析文档 {}/{} · 已发现 {} 张图片",
                            progress.docs_done, progress.docs_total, progress.images
                        )
                    }
                    Some(_) => "正在整理结果…".to_string(),
                    None => "只读取库内文档与 .assets 图片，不会写入 Quiet 库。".to_string(),
                };
                let cancel_hover = self.hover_value("qg:cancel-scan");
                let cancel = text_button(
                    &p,
                    "qg:cancel-scan",
                    TextButtonKind::Secondary,
                    cancel_hover,
                )
                .cursor_pointer()
                .child("取消扫描")
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("qg:cancel-scan", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.quiet_cancel_auto = false;
                    this.cancel_quiet_scan();
                    this.quiet_gallery_pending = false;
                    this.quiet_gallery = QuietGalleryPhase::Hidden;
                    cx.notify();
                }));
                body = body.child(
                    v_flex()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap(px(10.))
                        .child(icon_el(IconName::Loader, 28., p.text_tertiary))
                        .child(
                            div()
                                .text_size(px(metrics::TEXT_TITLE_M))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text)
                                .child("正在扫描 Quiet 仓库…"),
                        )
                        .child(
                            div()
                                .max_w(px(430.))
                                .text_center()
                                .text_size(px(metrics::TEXT_CAPTION))
                                .line_height(relative(metrics::LH_BODY))
                                .text_color(p.text_tertiary)
                                .child(hint),
                        )
                        .child(cancel),
                );
            }
            QuietGalleryPhase::Error(message) => {
                body = body.child(quiet_center_state(
                    IconName::TriangleAlert,
                    "这个 Quiet 仓库暂时不可用",
                    message.as_str(),
                    &p,
                ));
            }
            QuietGalleryPhase::Ready(gallery) => {
                if self.quiet_rows.is_empty() {
                    body = body.child(quiet_center_state(
                        IconName::Images,
                        "这个 Quiet 仓库里还没有图片",
                        "在 Quiet 文档里插入图片后，点右上角刷新。",
                        &p,
                    ));
                } else {
                    let this = cx.entity();
                    let rows = self.quiet_sizes.clone();
                    let list = v_virtual_list(
                        this,
                        "quiet-gallery-list",
                        rows,
                        move |app, range, window, cx| app.render_quiet_row_range(range, window, cx),
                    )
                    .track_scroll(&self.quiet_scroll)
                    .size_full();
                    let scroller = div()
                        .relative()
                        .flex_1()
                        .min_h(px(0.))
                        .px(px(GRID_PAD_X))
                        .child(list)
                        .child(Scrollbar::vertical(&self.quiet_scroll).viewport_from_layout());
                    body = body.child(scroller);
                    let _ = gallery;
                }
            }
        }

        area = area.child(body).child(toolbar);
        if matches!(self.quiet_gallery, QuietGalleryPhase::Ready(_)) && !self.quiet_rows.is_empty()
        {
            area = area.child(self.render_view_dock(cx));
        }

        // 导入进度细线（与图库一致）。
        if let Some(im) = &self.import {
            let frac = im.progress.clamp(0.0, 1.0);
            let width = (self.content_w.max(60.0)) * frac;
            area = area.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(2.5))
                    .bg(p.subtle)
                    .child(div().h_full().bg(p.accent).w(px(width))),
            );
        }
        area
    }

    /// 页头一行：「仓库名 · N 张」+ 库路径 + 刷新。
    fn render_quiet_header(&mut self, cx: &mut Context<Self>) -> Div {
        let p = self.palette;
        let total = self.quiet_gallery.total();
        let repo_name = self
            .active_quiet_repo()
            .map(|repo| repo.name.clone())
            .unwrap_or_else(|| "Quiet 图库".into());
        let root_text = self
            .quiet_gallery_root
            .as_ref()
            .map(|r| r.display().to_string())
            .or_else(|| self.active_quiet_repo().map(|repo| repo.path.clone()))
            .unwrap_or_default();
        let pending = self.quiet_gallery_pending;
        let refresh_hover = self.hover_value("qg:refresh");

        h_flex()
            .h(px(52.))
            .flex_shrink_0()
            .px(px(GRID_PAD_X))
            .gap(px(8.))
            .items_center()
            .child(quiet_icon_el(18., p.text_secondary))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(metrics::TEXT_TITLE_M))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(repo_name),
            )
            .when_some(total, |d, total| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(metrics::TEXT_CAPTION))
                        .text_color(p.text_tertiary)
                        .child(format!("{total} 张")),
                )
            })
            .child(div().flex_1().min_w(px(8.)))
            .when(!root_text.is_empty(), |d| {
                d.child(
                    div()
                        .max_w(px(420.))
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(metrics::TEXT_CAPTION))
                        .text_color(p.text_tertiary)
                        .child(root_text),
                )
            })
            .child(
                div()
                    .id("qg:refresh")
                    .flex_shrink_0()
                    .w(px(28.))
                    .h(px(28.))
                    .rounded(px(crate::palette::RADIUS_CONTROL))
                    .bg(alpha_mul(p.hover, refresh_hover))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!pending, |d| d.cursor_pointer())
                    .opacity(if pending { 0.45 } else { 1.0 })
                    .child(icon_el(
                        IconName::RefreshCw,
                        metrics::ICON_TOOLBAR,
                        if pending { p.text_tertiary } else { p.text_secondary },
                    ))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("qg:refresh", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if !this.quiet_gallery_pending {
                            if let NavSel::QuietRepo(id) = this.nav.clone() {
                                this.request_quiet_repo_scan(&id);
                                this.show_notice("正在刷新 Quiet 仓库…".into());
                            }
                        }
                        cx.notify();
                    })),
            )
    }

    fn render_quiet_row_range(
        &mut self,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let _ = window;
        let mode = self.quiet_layout_key.0;
        let cols = if mode >= 2 {
            1
        } else {
            self.quiet_layout_key.1.max(1)
        };
        let tile_w = self.quiet_layout_key.3 as f32 / 2.0;
        let card_h = if mode == 1 {
            quiet_row_tile_h(self.tile_scale)
        } else {
            tile_w
        };
        let rows = self.quiet_rows.clone();
        let flat = self.quiet_flat.clone();
        let visible = range.clone();
        let mut out: Vec<AnyElement> = Vec::with_capacity(range.len());
        for row_ix in range {
            let Some(row) = rows.get(row_ix) else {
                out.push(div().into_any_element());
                continue;
            };
            if mode >= 2 {
                match flat.get(row.start) {
                    Some(image) => out.push(
                        self.render_quiet_list_row(row.start == 0, row.start, image.clone(), cx)
                            .into_any_element(),
                    ),
                    None => out.push(div().into_any_element()),
                }
                continue;
            }
            let start = row.start;
            let end = (start + cols).min(flat.len());
            let images: Vec<QuietImage> = flat
                .get(start..end)
                .map(|slice| slice.to_vec())
                .unwrap_or_default();
            out.push(
                self.render_quiet_cards_row(start, images, tile_w, card_h, cx)
                    .into_any_element(),
            );
        }
        // 可见行已先占用后台槽位；这里按滚动方向把未来一到两屏排进队列。
        let px = if mode >= 2 { 256 } else { 512 };
        self.quiet_prefetch_around(&visible, cols, px);
        out
    }

    /// 滚动方向预取：可见视口前后留 1–2 屏作为保留窗口，把滚动方向前方的图片
    /// 以低优先级排进缩略图队列；窗口外的排队请求取消（在途的少量照常完成并进缓存）。
    /// 必须在可见行渲染之后调用，让可见请求先占后台槽位。
    fn quiet_prefetch_around(&mut self, visible: &std::ops::Range<usize>, cols: usize, px: u32) {
        let Some(root) = self.quiet_gallery_root.clone() else {
            return;
        };
        let rows = self.quiet_rows.clone();
        let flat = self.quiet_flat.clone();
        if rows.is_empty() || flat.is_empty() || visible.is_empty() {
            return;
        }
        let dir = self.quiet_thumbs.observe_visible(visible.start);
        let view_rows = visible.len().max(1);
        let ahead = (view_rows * 2).clamp(4, 12);
        let keep_lo_row = visible.start.saturating_sub(ahead);
        let keep_hi_row = (visible.end + ahead).min(rows.len());
        let keep_from = rows[keep_lo_row].start;
        let keep_to = (rows[keep_hi_row - 1].start + cols).min(flat.len());
        self.quiet_thumbs.cancel_outside(keep_from, keep_to);
        let (ahead_lo, ahead_hi) = if dir >= 0 {
            (visible.end, keep_hi_row)
        } else {
            (keep_lo_row, visible.start)
        };
        for row_ix in ahead_lo..ahead_hi {
            let start = rows[row_ix].start;
            let end = (start + cols).min(flat.len());
            for (i, image) in flat[start..end].iter().enumerate() {
                if image.ext() == "svg" {
                    continue;
                }
                let key = (image.abs_path(&root), px);
                self.quiet_thumbs
                    .request(&key, start + i, &self.bg, QuietThumbPriority::Prefetch);
            }
        }
    }

    /// 按文档分组暂不启用，保留以备后续。
    #[allow(dead_code)]
    fn quiet_images_slice(&self, group: usize, start: usize, cols: usize) -> Vec<QuietImage> {
        let QuietGalleryPhase::Ready(gallery) = &self.quiet_gallery else {
            return Vec::new();
        };
        if group < gallery.groups.len() {
            let images = &gallery.groups[group].images;
            let end = (start + cols).min(images.len());
            images.get(start..end).map(|s| s.to_vec()).unwrap_or_default()
        } else {
            let images = &gallery.uncategorized;
            let end = (start + cols).min(images.len());
            images.get(start..end).map(|s| s.to_vec()).unwrap_or_default()
        }
    }

    /// 按文档分组暂不启用，保留以备后续：组头（文档标题 + 所在 Quiet 文件夹）。
    #[allow(dead_code)]
    fn render_quiet_group_header(&mut self, group: usize) -> Div {
        let p = self.palette;
        let (title, subtitle, count) = {
            let QuietGalleryPhase::Ready(gallery) = &self.quiet_gallery else {
                return v_flex();
            };
            if group < gallery.groups.len() {
                let doc = &gallery.groups[group];
                let folder = if doc.folder.is_empty() {
                    "根目录".to_string()
                } else {
                    doc.folder.clone()
                };
                (doc.title.clone(), folder, doc.images.len())
            } else {
                (
                    "未归类".to_string(),
                    "未被文档引用或解析不到归属".to_string(),
                    gallery.uncategorized.len(),
                )
            }
        };
        let first = group == 0;
        v_flex()
            .h(px(QUIET_GROUP_H))
            .justify_end()
            .gap(px(2.))
            .pb(px(8.))
            .when(!first, |d| d.pt(px(10.)))
            .child(
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .child(icon_el(
                        if self.quiet_is_uncategorized_group(group) {
                            IconName::FolderOpen
                        } else {
                            IconName::FileText
                        },
                        13.,
                        p.text_tertiary,
                    ))
                    .child(
                        div()
                            .min_w(px(0.))
                            .text_size(px(metrics::TEXT_BODY))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.text)
                            .text_ellipsis()
                            .child(title),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(metrics::TEXT_CAPTION))
                            .text_color(p.text_tertiary)
                            .child(format!("{count} 张")),
                    ),
            )
            .child(
                div()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .text_color(p.text_tertiary)
                    .text_ellipsis()
                    .child(subtitle),
            )
    }

    /// 按文档分组暂不启用，保留以备后续。
    #[allow(dead_code)]
    fn quiet_is_uncategorized_group(&self, group: usize) -> bool {
        match &self.quiet_gallery {
            QuietGalleryPhase::Ready(gallery) => group >= gallery.groups.len(),
            _ => false,
        }
    }

    fn render_quiet_cards_row(
        &mut self,
        start: usize,
        images: Vec<QuietImage>,
        card_w: f32,
        card_h: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut row = h_flex().gap(px(QUIET_CARD_GAP)).items_start();
        for (i, image) in images.iter().enumerate() {
            let first = start == 0 && i == 0;
            row = row.child(self.quiet_card(image, first, start + i, card_w, card_h, cx));
        }
        row
    }

    fn quiet_card(
        &mut self,
        image: &QuietImage,
        first: bool,
        flat_ix: usize,
        card_w: f32,
        card_h: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let key = format!("qg:{}", image.rel);
        let hover = self.hover_value(&key);
        let root = self
            .quiet_gallery_root
            .clone()
            .unwrap_or_else(|| PathBuf::from("."));
        let abs = image.abs_path(&root);
        let thumb = self
            .quiet_thumbs
            .thumb(image, flat_ix, &root, &self.bg, 512);
        let has_thumb = thumb.is_some();
        let failed = self.quiet_thumbs.failed(&(abs.clone(), 512));
        let name = image.name.clone();
        let abs_for_menu = abs.clone();
        let name_for_menu = name.clone();
        let image_for_preview = image.clone();

        let mut card = div()
            .id(key.clone())
            .relative()
            .w(px(card_w))
            .h(px(card_h))
            .flex_shrink_0()
            .rounded(px(crate::palette::RADIUS_CARD))
            .border_1()
            .border_color(p.card_border)
            .overflow_hidden()
            .cursor_pointer()
            // 缩略图未就绪：与图库一致的静态骨架底色占位，就绪后原位淡入替换。
            .when(!has_thumb, |d| d.bg(skeleton::skeleton_base(&p)))
            .children(thumb.map(|path| {
                img(path.as_path())
                    .absolute()
                    .inset_0()
                    .size_full()
                    .rounded(px(inner_border_radius(crate::palette::RADIUS_CARD, 1.0)))
                    .object_fit(ObjectFit::Cover)
                    .image_cache(&self.image_cache)
                    .with_animation(
                        ElementId::Name(format!("qg-fade:{}", image.rel).into()),
                        Animation::new(std::time::Duration::from_millis(160))
                            .with_easing(ease_out_quint()),
                        |el, delta| el.opacity(delta),
                    )
            }))
            .when(!has_thumb && failed, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon_el(IconName::ImageOff, 18., p.text_tertiary)),
                )
            })
            .when(hover > 0.02, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(40.))
                        .px(px(9.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .bg(hsla(0., 0., 0., 0.62 * hover.min(1.0)))
                        .rounded_b(px(inner_border_radius(
                            crate::palette::RADIUS_CARD,
                            1.0,
                        )))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(metrics::TEXT_BADGE))
                                .text_color(hsla(0., 0., 1., 0.92))
                                .child(name.clone()),
                        )
                        .child(
                            div()
                                .id(format!("qg:import:{0}", image.rel))
                                .flex_shrink_0()
                                .h(px(22.))
                                .px(px(7.))
                                .rounded(px(6.))
                                .bg(hsla(0., 0., 1., 0.92))
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .cursor_pointer()
                                .child(icon_el(IconName::Download, 11., hsla(0., 0., 0.1, 1.)))
                                .child(
                                    div()
                                        .text_size(px(metrics::TEXT_BADGE))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(hsla(0., 0., 0.1, 1.))
                                        .child("导入"),
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener({
                                        let abs = abs_for_menu.clone();
                                        let name = name_for_menu.clone();
                                        move |this, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.open_quiet_import_menu(
                                                abs.clone(),
                                                name.clone(),
                                                ev.position,
                                                cx,
                                            );
                                        }
                                    }),
                                ),
                        ),
                )
            })
            .on_hover(cx.listener({
                let key = key.clone();
                move |this, h: &bool, _, cx| {
                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    if ev.click_count >= 2 {
                        return;
                    }
                    this.open_quiet_image_preview(&image_for_preview);
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_quiet_import_menu(
                        abs_for_menu.clone(),
                        name_for_menu.clone(),
                        ev.position,
                        cx,
                    );
                }),
            );
        #[cfg(feature = "devtools")]
        {
            if first {
                card = card.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.quiet_card_first.clone(),
                ));
            }
        }
        card
    }

    /// 列表模式单行：48px 高，缩略图 + 名称 + 相对路径 + 文件大小（与图库列表同高）。
    fn render_quiet_list_row(
        &mut self,
        first: bool,
        flat_ix: usize,
        image: QuietImage,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let key = format!("qg:{}", image.rel);
        let hover = self.hover_value(&key);
        let root = self
            .quiet_gallery_root
            .clone()
            .unwrap_or_else(|| PathBuf::from("."));
        let abs = image.abs_path(&root);
        let thumb = self
            .quiet_thumbs
            .thumb(&image, flat_ix, &root, &self.bg, 256);
        let has_thumb = thumb.is_some();
        let failed = self.quiet_thumbs.failed(&(abs.clone(), 256));
        let name = image.name.clone();
        let rel = image.rel.clone();
        let size_text = crate::fake::fmt_size(image.size);
        let abs_for_menu = abs.clone();
        let name_for_menu = name.clone();
        let image_for_preview = image.clone();
        let mut row = h_flex()
            .id(key.clone())
            .h(px(QUIET_LIST_ROW_H))
            .px(px(10.))
            .gap(px(10.))
            .items_center()
            .rounded(px(crate::palette::RADIUS_CONTROL))
            .cursor_pointer()
            .bg(alpha_mul(p.hover, hover))
            .child(
                div()
                    .relative()
                    .w(px(32.))
                    .h(px(32.))
                    .flex_shrink_0()
                    .rounded(px(6.))
                    .overflow_hidden()
                    .when(!has_thumb, |d| d.bg(skeleton::skeleton_base(&p)))
                    .children(thumb.map(|path| {
                        img(path.as_path())
                            .absolute()
                            .inset_0()
                            .size_full()
                            .rounded(px(5.))
                            .object_fit(ObjectFit::Cover)
                            .image_cache(&self.image_cache)
                            .with_animation(
                                ElementId::Name(format!("qg-fade:{}", image.rel).into()),
                                Animation::new(std::time::Duration::from_millis(160))
                                    .with_easing(ease_out_quint()),
                                |el, delta| el.opacity(delta),
                            )
                    }))
                    .when(!has_thumb && failed, |d| {
                        d.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon_el(IconName::ImageOff, 14., p.text_tertiary)),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(metrics::TEXT_BODY))
                    .text_color(p.text)
                    .child(name),
            )
            .child(
                div()
                    .max_w(px(320.))
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .text_color(p.text_tertiary)
                    .child(rel),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .text_color(p.text_tertiary)
                    .child(size_text),
            )
            .on_hover(cx.listener({
                let key = key.clone();
                move |this, h: &bool, _, cx| {
                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    if ev.click_count >= 2 {
                        return;
                    }
                    this.open_quiet_image_preview(&image_for_preview);
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_quiet_import_menu(
                        abs_for_menu.clone(),
                        name_for_menu.clone(),
                        ev.position,
                        cx,
                    );
                }),
            );
        #[cfg(feature = "devtools")]
        {
            if first {
                row = row.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.quiet_card_first.clone(),
                ));
            }
        }
        row
    }

    /// 右键 / 悬停「导入」共用：弹出目标文件夹菜单（默认收件箱）。
    fn open_quiet_import_menu(
        &mut self,
        abs: PathBuf,
        name: String,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = Some(ContextMenu {
            kind: ContextMenuKind::QuietImage { abs, name },
            pos,
        });
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }
}

fn quiet_center_state(icon: IconName, title: &str, hint: &str, p: &crate::palette::Palette) -> Div {
    v_flex()
        .flex_1()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .child(icon_el(icon, 28., p.text_tertiary))
        .child(
            div()
                .text_size(px(metrics::TEXT_TITLE_M))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text)
                .child(title.to_string()),
        )
        .child(
            div()
                .max_w(px(420.))
                .text_center()
                .text_size(px(metrics::TEXT_CAPTION))
                .line_height(relative(metrics::LH_BODY))
                .text_color(p.text_tertiary)
                .child(hint.to_string()),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use fullfold_core::quiet_gallery::{QuietDocGroup, QuietImage};

    fn image(rel: &str) -> QuietImage {
        QuietImage {
            rel: rel.to_string(),
            name: rel.rsplit('/').next().unwrap_or(rel).to_string(),
            mtime: 0,
            size: 1,
        }
    }

    fn doc(title: &str, count: usize) -> QuietDocGroup {
        QuietDocGroup {
            doc_rel: format!("{title}.xml"),
            title: title.to_string(),
            folder: String::new(),
            images: (0..count)
                .map(|i| image(&format!(".assets/{title}-{i}.png")))
                .collect(),
        }
    }

    #[::core::prelude::v1::test]
    fn rows_put_group_headers_before_column_chunks_and_uncategorized_last() {
        let gallery = QuietGallery {
            groups: vec![doc("a", 5), doc("b", 2)],
            uncategorized: vec![image(".assets/u.png")],
            total_images: 8,
            docs_total: 2,
        };
        let rows = build_quiet_rows(&gallery, 3);
        assert_eq!(
            rows,
            vec![
                QuietRow::GroupHeader { group: 0 },
                QuietRow::Cards { group: 0, start: 0 },
                QuietRow::Cards { group: 0, start: 3 },
                QuietRow::GroupHeader { group: 1 },
                QuietRow::Cards { group: 1, start: 0 },
                QuietRow::GroupHeader { group: 2 },
                QuietRow::Cards { group: 2, start: 0 },
            ],
            "每组先组头再按列切卡片行，未归类桶紧随其后"
        );
        // 空库没有任何行；零列按 1 列兜底（每张卡片各占一行）。
        assert!(build_quiet_rows(&QuietGallery::default(), 4).is_empty());
        assert_eq!(build_quiet_rows(&gallery, 0).len(), 3 + 5 + 2 + 1);
    }

    #[::core::prelude::v1::test]
    fn thumb_cache_keeps_hits_and_remembers_failures() {
        let mut cache = QuietThumbCache::new();
        let key = (PathBuf::from(".assets/a.png"), 512u32);
        assert!(cache.get(&key).is_none());
        cache.insert(key.clone(), PathBuf::from("cache/a.jpg"));
        assert_eq!(cache.get(&key), Some(PathBuf::from("cache/a.jpg")));
        let failed = (PathBuf::from(".assets/b.png"), 512u32);
        cache.mark_failed(failed.clone());
        assert!(cache.failed(&failed));
        assert!(cache.get(&failed).is_none());
        // SVG 直接给原图路径，不排队缩略图任务。
        let svg = QuietImage {
            rel: ".assets/logo.svg".into(),
            name: "logo.svg".into(),
            mtime: 0,
            size: 1,
        };
        let bg = crate::bg::Bg::start();
        let thumb = cache.thumb(&svg, 0, std::path::Path::new("C:/quiet"), &bg, 512);
        assert_eq!(thumb, Some(PathBuf::from("C:/quiet/.assets/logo.svg")));
    }

    #[::core::prelude::v1::test]
    fn thumb_queue_bounds_inflight_and_cancels_outside_window() {
        let bg = crate::bg::Bg::start();
        let mut cache = QuietThumbCache::new();
        for i in 0..QUIET_THUMB_INFLIGHT {
            cache.request(
                &(PathBuf::from(format!("busy{i}.png")), 512),
                i,
                &bg,
                QuietThumbPriority::Visible,
            );
        }
        assert_eq!(
            cache.pending.len(),
            QUIET_THUMB_INFLIGHT,
            "后台在途槽位必须有上限"
        );
        for i in QUIET_THUMB_INFLIGHT..QUIET_THUMB_INFLIGHT + 6 {
            cache.request(
                &(PathBuf::from(format!("ahead{i}.png")), 512),
                i,
                &bg,
                QuietThumbPriority::Prefetch,
            );
        }
        assert_eq!(cache.queue.len(), 6, "槽位占满后的请求留在 UI 队列");
        // 灯箱类固定请求不被换窗取消。
        cache.request_pinned(&(PathBuf::from("pinned.png"), 512), &bg);
        assert_eq!(cache.queue.len(), 7);
        // 平铺下标 0..10 之外（10、11、12、13）的排队项在换窗后被取消。
        cache.cancel_outside(0, 10);
        let left: Vec<usize> = cache.queue.iter().map(|(_, _, ix)| *ix).collect();
        assert_eq!(
            left,
            vec![QUIET_THUMB_PINNED, QUIET_THUMB_INFLIGHT, QUIET_THUMB_INFLIGHT + 1],
            "固定请求保留，窗口内的排队请求保序保留，窗口外取消"
        );
    }

    #[::core::prelude::v1::test]
    fn visible_request_promotes_queued_prefetch_without_duplicates() {
        let bg = crate::bg::Bg::start();
        let mut cache = QuietThumbCache::new();
        for i in 0..QUIET_THUMB_INFLIGHT {
            cache.request(
                &(PathBuf::from(format!("busy{i}.png")), 512),
                i,
                &bg,
                QuietThumbPriority::Visible,
            );
        }
        let promoted = (PathBuf::from("far.png"), 512u32);
        cache.request(&promoted, 100, &bg, QuietThumbPriority::Prefetch);
        cache.request(
            &(PathBuf::from("other.png"), 512u32),
            101,
            &bg,
            QuietThumbPriority::Prefetch,
        );
        assert_eq!(cache.queue.len(), 2);
        // 同一键以可见身份再请求：不重复入队，并插到队首（下一批先发）。
        cache.request(&promoted, 100, &bg, QuietThumbPriority::Visible);
        assert_eq!(cache.queue.len(), 2);
        assert_eq!(
            cache.queue.front().map(|(k, px, _)| (k.clone(), *px)),
            Some(promoted),
        );
        // 已缓存的键不再入队。
        cache.insert((PathBuf::from("cached.png"), 512u32), PathBuf::from("c.jpg"));
        cache.request(
            &(PathBuf::from("cached.png"), 512u32),
            102,
            &bg,
            QuietThumbPriority::Visible,
        );
        assert_eq!(cache.queue.len(), 2);
    }

    #[::core::prelude::v1::test]
    fn observe_visible_tracks_scroll_direction_and_resets_on_clear() {
        let mut cache = QuietThumbCache::new();
        assert_eq!(cache.observe_visible(10), 1, "首次进入按向下预取");
        assert_eq!(cache.observe_visible(12), 1);
        assert_eq!(cache.observe_visible(7), -1, "向上滚动应切换方向");
        assert_eq!(cache.observe_visible(7), -1, "停住时沿用上次方向");
        cache.clear();
        assert_eq!(cache.observe_visible(20), 1, "清空后回到默认向下");
    }

    #[::core::prelude::v1::test]
    fn flatten_dedupes_and_sorts_by_name_then_path() {
        // a.png 同时被两篇文档引用：平铺后只能出现一次；顺序按文件名（忽略大小写）。
        let gallery = QuietGallery {
            groups: vec![
                doc("a", 2),
                QuietDocGroup {
                    doc_rel: "b.xml".into(),
                    title: "b".into(),
                    folder: String::new(),
                    images: vec![image(".assets/a-1.png"), image(".assets/Zeta.png")],
                },
            ],
            uncategorized: vec![
                image(".assets/a-0.png"),
                image(".assets/alpha.png"),
                image(".assets/Beta.PNG"),
            ],
            total_images: 5,
            docs_total: 2,
        };
        let flat = flatten_quiet_images(&gallery);
        let rels: Vec<&str> = flat.iter().map(|i| i.rel.as_str()).collect();
        assert_eq!(
            rels,
            vec![
                ".assets/a-0.png",
                ".assets/a-1.png",
                ".assets/alpha.png",
                ".assets/Beta.PNG",
                ".assets/Zeta.png",
            ],
            "应跨分组去重并按文件名稳定排序"
        );
        // 同一输入重复调用顺序一致（稳定）。
        assert_eq!(flatten_quiet_images(&gallery), flat);
        assert!(flatten_quiet_images(&QuietGallery::default()).is_empty());
    }

    #[::core::prelude::v1::test]
    fn flat_rows_chunk_all_images_by_columns() {
        assert!(build_flat_rows(0, 4).is_empty());
        assert_eq!(
            build_flat_rows(5, 3),
            vec![QuietFlatRow { start: 0 }, QuietFlatRow { start: 3 }]
        );
        assert_eq!(build_flat_rows(3, 3).len(), 1);
        // 零列按 1 列兜底：每张图各占一行。
        assert_eq!(build_flat_rows(3, 0).len(), 3);
    }

    #[::core::prelude::v1::test]
    fn layout_metrics_match_gallery_engine() {
        // 列表模式：单列全宽。
        let (mode, cols, tile_w) = quiet_layout_metrics(1200.0, 2, 200.0);
        assert_eq!((mode, cols), (2, 1));
        assert!((tile_w - (1200.0 - GRID_PAD_X * 2.0)).abs() < 0.5);
        // 瀑布流：列数按目标宽求整（与图库同一公式），夹在 2..=9。
        let (_, cols, tile_w) = quiet_layout_metrics(1200.0, 0, 200.0);
        assert_eq!(cols, 6);
        assert!((tile_w - 184.67).abs() < 0.5, "tile_w={tile_w}");
        // 密度滑块两端：更小的目标宽 → 更多列；更大的目标宽 → 更少列。
        let (_, cols_small, _) = quiet_layout_metrics(1200.0, 0, 145.0);
        let (_, cols_big, _) = quiet_layout_metrics(1200.0, 0, 355.0);
        assert!(cols_small > cols_big, "{cols_small} vs {cols_big}");
        // 极窄窗口：与图库一致兜底 2 列。
        let (_, cols, _) = quiet_layout_metrics(300.0, 0, 200.0);
        assert_eq!(cols, 2);
        // 密度值越界会被夹紧（145–355 口径外的输入不改变列数上限行为）。
        let (_, c1, _) = quiet_layout_metrics(1200.0, 0, 10.0);
        let (_, c2, _) = quiet_layout_metrics(1200.0, 0, 145.0);
        assert_eq!(c1, c2);
    }

    #[::core::prelude::v1::test]
    fn repo_id_strips_windows_verbatim_prefix() {
        // verbatim 前缀一律剥掉；Windows 再统一小写（canonicalize 本身按平台行为）。
        let id = quiet_repo_id(r"\\?\C:\tmp\NotExistingDir\Lib");
        assert!(!id.starts_with("//?/"), "不应保留 verbatim 前缀：{id}");
        if cfg!(windows) {
            assert_eq!(id, "c:/tmp/notexistingdir/lib");
        } else {
            assert_eq!(id, "C:/tmp/NotExistingDir/Lib");
        }
    }

    #[::core::prelude::v1::test]
    fn push_quiet_repo_dedupes_by_name_or_path() {
        let base = std::env::temp_dir().join(format!(
            "fullfold_qg_repos_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let lib_a = base.join("doc");
        let lib_b = base.join("工作 库");
        std::fs::create_dir_all(&lib_a).unwrap();
        std::fs::create_dir_all(&lib_b).unwrap();

        let mut repos: Vec<QuietRepo> = Vec::new();
        let (ix, added) = push_quiet_repo(&mut repos, "doc", &lib_a.display().to_string());
        assert!(added);
        assert_eq!(ix, 0);
        assert!(repos[0].available, "已存在的目录应可用");

        // 同一路径再导入：命中已有条目，不重复。
        let (ix2, added2) = push_quiet_repo(&mut repos, "别名", &lib_a.display().to_string());
        assert!(!added2);
        assert_eq!(ix2, 0);
        // 同名不同路径：按「同名去重」也命中已有条目。
        let (ix3, added3) = push_quiet_repo(&mut repos, "doc", &lib_b.display().to_string());
        assert!(!added3);
        assert_eq!(ix3, 0);

        let (_, added4) = push_quiet_repo(&mut repos, "工作", &lib_b.display().to_string());
        assert!(added4);
        assert_eq!(repos.len(), 2);
        assert_ne!(repos[0].id, repos[1].id, "不同仓库 id 必须不同");

        // 不存在的目录：条目仍可创建，但标记为失联。
        let missing = base.join("missing");
        let mut repos2 = Vec::new();
        push_quiet_repo(&mut repos2, "lost", &missing.display().to_string());
        assert!(!repos2[0].available);
        assert!(!quiet_repo_available(&missing.display().to_string()));
        assert!(quiet_repo_available(&lib_a.display().to_string()));

        // 每个仓库的缓存文件名不同且可安全落盘。
        let cache_a = quiet_repo_cache_name(&repos[0].id);
        let cache_b = quiet_repo_cache_name(&repos[1].id);
        assert_ne!(cache_a, cache_b);
        assert!(cache_a.starts_with("quiet-gallery-") && cache_a.ends_with(".json"));
        assert!(!cache_a.contains(['/', '\\', ' ', ':']), "{cache_a}");

        let _ = std::fs::remove_dir_all(&base);
    }
}
