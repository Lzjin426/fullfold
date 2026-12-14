//! Quiet gallery state scoped to the main window.

use crate::*;

pub(crate) struct QuietState {
    /// Quiet 图库：已导入仓库列表（侧栏条目来源）、当前所处仓库、行模型与缩略图缓存。
    pub(crate) phase: ui::quiet_gallery_view::QuietGalleryPhase,
    pub(crate) root: Option<PathBuf>,
    pub(crate) pending: bool,
    /// 已导入侧栏的 Quiet 仓库（与 settings.quiet_repos 同步持久化）。
    pub(crate) repos: Vec<ui::quiet_gallery_view::QuietRepo>,
    /// 已扫描过仓库的图片计数（侧栏行用；切走不丢，换库时重建）。
    pub(crate) repo_counts: HashMap<String, usize>,
    /// 当前扫描结果对应的仓库 id；切仓库后旧结果据此丢弃。
    pub(crate) loaded_repo: Option<String>,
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
    pub(crate) owners: HashMap<String, String>,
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
}

impl QuietState {
    /// Reset the library-specific view while preserving the original cancellation order.
    pub(crate) fn reset_for_library(&mut self) {
        self.thumbs.clear();
        self.epoch += 1;
        self.layout_key = (0, 0, self.epoch, 0);
        self.phase = ui::quiet_gallery_view::QuietGalleryPhase::Hidden;
        self.root = None;
        self.pending = false;
        self.loaded_repo = None;
        self.flat = Rc::new(Vec::new());
        self.obsidian_picker = None;
        self.owners.clear();
        self.repo_counts.clear();
        self.cancel_auto = false;
        self.selection.clear();
        self.anchor_rel = None;
        self.hovered = None;
        self.marquee = None;
        self.marquee_anchor = None;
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
        let alive: std::collections::HashSet<&str> =
            self.flat.iter().map(|image| image.rel.as_str()).collect();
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
