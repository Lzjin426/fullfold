//! Quiet 图库视图：只读浏览已导入 Quiet 仓库里的图片，常规图库式平铺网格；
//! 点图看单图灯箱，单张导入图库。
//!
//! 扫描与增量缓存都在 `fullfold_core::quiet_gallery` 与后台线程完成；
//! 这里只负责排版、缩略图请求与交互。不做轮询：进入仓库与手动刷新触发扫描。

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
    if crate::platform::caps().case_insensitive_fs {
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

mod state;
mod gallery;
mod cards;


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
#[path = "../../../tests/unit/ui_quiet_gallery_view_tests.rs"]
mod tests;
