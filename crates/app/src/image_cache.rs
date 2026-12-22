//! 有界图片缓存：按解码后字节数做 LRU，淘汰时同步释放 GPU 纹理。
//!
//! GPUI 的全局资产缓存（`App::asset_entry`）会一直保留已解码的 `RenderImage`，
//! 只在显式 `remove_asset` 时移除。万级图库连续滚动会因此把每张 512 px 缩略图
//! 的 RGBA 位图与纹理都留在进程里，内存峰值可以到 GB 级。这里提供
//! `ImageCache` 的一个有界实现：超过字节预算或条目上限时按最久未使用顺序淘汰，
//! 并对被淘汰的图片调用 `App::drop_image`，让纹理从所有窗口的 sprite atlas 移除。

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;

use gpui_kit::*;

/// 网页演示版专属预算（wasm）：720 px 2x 高清列表缩略图 + 浏览器单标签页，64 MB 封顶。
#[cfg(any(target_family = "wasm", test))]
pub(crate) const WEB_IMAGE_BUDGET_BYTES: usize = 64 * 1024 * 1024;
/// 网页演示版条目上限（wasm）：96 条 ≈ 首屏 + 前后两屏缩略图。
#[cfg(any(target_family = "wasm", test))]
pub(crate) const WEB_IMAGE_ENTRY_CAP: usize = 96;

/// 图片缓存默认字节预算：图库/预览共用。
///
/// 桌面端收紧到 72 MB ≈ 72 张 512 px RGBA 缩略图，配 360 条上限；解码后的 RGBA
/// 位图与 GPU 图集常驻各占一份，稳妥档位在保持滚动顺滑的同时显著压住峰值内存。
/// 网页演示版是浏览器单线程 + 单标签页：720 px 2x 列表缩略图 + 64 MB 预算即可覆盖
/// 首屏与相邻带，淘汰时同样立刻 `drop_image`，内存峰值不再随滚动无限上涨。
#[cfg(target_family = "wasm")]
pub(crate) const IMAGE_BUDGET_BYTES: usize = WEB_IMAGE_BUDGET_BYTES;
#[cfg(not(target_family = "wasm"))]
pub(crate) const IMAGE_BUDGET_BYTES: usize = 72 * 1024 * 1024;
/// 条目上限兜底：极小缩略图也不允许无限增长；网页版 96，桌面端 360。
#[cfg(target_family = "wasm")]
pub(crate) const IMAGE_ENTRY_CAP: usize = WEB_IMAGE_ENTRY_CAP;
#[cfg(not(target_family = "wasm"))]
pub(crate) const IMAGE_ENTRY_CAP: usize = 360;

/// 阅读器 / 预览独立图片缓存预算：正文内联图、小红书图集、详情灯箱与预览大图
/// 使用独立 LRU 池，不与左侧剪藏封面、主图库或 iCloud 网格挤占同一 72 MB 预算。
#[cfg(target_family = "wasm")]
pub(crate) const READER_IMAGE_BUDGET_BYTES: usize = 48 * 1024 * 1024;
#[cfg(not(target_family = "wasm"))]
pub(crate) const READER_IMAGE_BUDGET_BYTES: usize = 64 * 1024 * 1024;
/// 阅读器缓存条目上限：正文多图与胶片条小图兜底。
#[cfg(target_family = "wasm")]
pub(crate) const READER_IMAGE_ENTRY_CAP: usize = 80;
#[cfg(not(target_family = "wasm"))]
pub(crate) const READER_IMAGE_ENTRY_CAP: usize = 200;

/// 切后台 / 最小化超过 30 秒后的冷缓存收缩目标：按最近最少使用压到低水位，
/// 保留近期可见条目与钉住的大图，释放离屏冷图片占用的位图与纹理。
pub(crate) const COLD_SHRINK_BUDGET_BYTES: usize = 24 * 1024 * 1024;
/// 冷缓存收缩后的条目上限（与低水位配合，防止极小图撑满条数）。
pub(crate) const COLD_SHRINK_ENTRY_CAP: usize = 120;
/// Gallery 回访保留集条数上限：覆盖主图库宽屏首屏 32~48 张，绝不无限 pin。
pub(crate) const GALLERY_REVISIT_MAX_ENTRIES: usize = 48;
/// Gallery 回访保留集字节上限：按 48 张 512 RGBA 缩略图预留，仍受主预算 72/64 MiB 约束。
pub(crate) const GALLERY_REVISIT_MAX_BYTES: usize = 48 * 1024 * 1024;

/// 只读就绪查询结果：不触发加载、不解码、不刷新 LRU。
#[derive(Clone, Debug)]
pub(crate) enum ImageReadiness {
    /// 缓存没有该资源条目（尚未请求或已被淘汰）。
    Missing,
    /// 条目已创建但位图仍在异步解码。
    Pending,
    /// 位图已就绪，可直接同步绘制并复用句柄。
    Ready(Arc<RenderImage>),
    /// 解码失败，应保持稳定占位而不是反复重试。
    Failed,
}

/// 单张缩略图的显示计划：暖图当帧直出、冷路径保留底色、同图旧位图过渡。
#[derive(Clone, Debug, Default)]
pub(crate) struct ThumbPresentation {
    /// 当前位图未就绪时必须保留占位底色，绝不提前撤底露空洞。
    pub(crate) show_backdrop: bool,
    /// 当前路径的位图已就绪，当帧可满亮揭示。
    pub(crate) current_ready: bool,
    /// 当前位图句柄（仅就绪时提供）。
    pub(crate) current_image: Option<Arc<RenderImage>>,
    /// 同图旧路径仍可画时继续绘制旧位图，等新位图就绪后原子替换。
    pub(crate) fallback_image: Option<Arc<RenderImage>>,
}

impl ThumbPresentation {
    /// 是否允许按「已就绪」跳过淡入并直接揭示（暖图或仍可画的旧图）。
    pub(crate) fn reveal_ready(&self) -> bool {
        self.current_ready || self.fallback_image.is_some()
    }
}

struct Entry {
    /// 仅测试构造的假条目为 `None`（不持有 GPUI 图片句柄）。
    item: Option<ImageCacheItem>,
    bytes: usize,
    /// 测试专用：模拟异步解码完成后的真实字节数（`None` 表示仍在解码）。
    #[cfg(test)]
    test_decoded_bytes: Option<usize>,
    /// 测试专用：模拟已解码完成、可直接返回的位图句柄。
    #[cfg(test)]
    test_ready_image: Option<Arc<RenderImage>>,
    /// 测试专用：模拟解码失败。
    #[cfg(test)]
    test_failed: bool,
}

fn drop_entry_image(entry: Entry, window: &mut Window, cx: &mut App) {
    if let Some(item) = entry.item
        && let Some(Ok(image)) = item.get()
    {
        cx.drop_image(image, Some(window));
    }
}

/// 按字节预算淘汰的图片缓存。
pub(crate) struct BudgetedImageCache {
    entries: HashMap<Resource, Entry>,
    /// 队首最久未使用，队尾最近使用；只含普通条目，钉住的超大图不在其中。
    order: VecDeque<Resource>,
    /// 当前需要保留的大图：包括解码后单张就超过整体预算的原图（如 46 MP 原图约
    /// 178 MB），以及当前预览正在显示的原图（即使略小于预算，例如 71 MiB 原图 +
    /// 底垫缩略图/胶片条也会超预算）。若参与 LRU 淘汰，其他缩略图一加载就会把它
    /// 挤出缓存，每帧触发整图重解码，预览原地反复退回缩略图并持续重绘。这里把它
    /// 钉住：同一时刻最多一张，预算只约束其余条目；关闭预览/切图显式 `release`，
    /// 或更新的大图到来时替换并释放旧图。
    pinned: Option<Resource>,
    /// 切图淡出期间额外暂留的旧图（97ms 内不得被 LRU 淘汰）；同一时刻最多再保留一张。
    pinned_aux: Option<Resource>,
    /// 可见 Gallery 缩略图保留区：切到剪藏浏览时不被 Clips 解码挤出纹理；
    /// 保留条目从主预算内划出额度，总数与总字节仍受主预算/条目上限约束。
    protected: HashSet<Resource>,
    /// Gallery 回访保留集：离开 Gallery 时冻结的最后真实首屏，独立有界配额，
    /// 优先级低于当前活动可见集但高于普通 LRU。
    revisit_protected: HashSet<Resource>,
    /// 回访保留集内的淘汰顺序（最旧在前）。
    revisit_order: VecDeque<Resource>,
    /// 已插入但尚未完成异步解码（`bytes == 0`）的资源；每次加载/淘汰前核对完成态并补记账，
    /// 避免滚走后解码完成却始终按 0 字节计入预算。
    pending_bytes: Vec<Resource>,
    bytes: usize,
    budget: usize,
    entry_cap: usize,
    /// 仅诊断：累计淘汰总数与「保护项被迫淘汰」次数（矩阵 2 断言后者为 0）。
    evictions_total: u64,
    protected_evictions_total: u64,
}

impl BudgetedImageCache {
    pub(crate) fn new(budget: usize) -> Self {
        Self::with_limits(budget, IMAGE_ENTRY_CAP)
    }

    pub(crate) fn with_limits(budget: usize, entry_cap: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            pinned: None,
            pinned_aux: None,
            protected: HashSet::new(),
            revisit_protected: HashSet::new(),
            revisit_order: VecDeque::new(),
            pending_bytes: Vec::new(),
            bytes: 0,
            budget,
            entry_cap: entry_cap.max(1),
            evictions_total: 0,
            protected_evictions_total: 0,
        }
    }

    /// 取出并归还全部条目与预算记账（调用方负责释放纹理），用于清空缓存 / 切换图库。
    fn drain_for_clear(&mut self) -> Vec<Entry> {
        self.order.clear();
        self.pinned = None;
        self.pinned_aux = None;
        self.protected.clear();
        self.revisit_protected.clear();
        self.revisit_order.clear();
        self.pending_bytes.clear();
        self.bytes = 0;
        self.entries.drain().map(|(_, entry)| entry).collect()
    }

    /// 释放全部图片（切换图库时调用），避免旧缩略图、原图位图与纹理滞留。
    pub(crate) fn clear(&mut self, window: &mut Window, cx: &mut App) {
        for entry in self.drain_for_clear() {
            drop_entry_image(entry, window, cx);
        }
    }

    fn is_pinned(&self, resource: &Resource) -> bool {
        self.pinned.as_ref() == Some(resource) || self.pinned_aux.as_ref() == Some(resource)
    }

    fn touch(&mut self, resource: &Resource) {
        if self.is_pinned(resource) {
            return;
        }
        if let Some(pos) = self.order.iter().position(|k| k == resource) {
            self.order.remove(pos);
        }
        self.order.push_back(resource.clone());
        if self.revisit_protected.contains(resource) {
            if let Some(pos) = self.revisit_order.iter().position(|k| k == resource) {
                self.revisit_order.remove(pos);
            }
            self.revisit_order.push_back(resource.clone());
        }
    }

    /// 移除一个条目并归还记账，不释放纹理（由调用方用 `drop_entry_image` 释放）。
    fn remove_entry(&mut self, resource: &Resource) -> Option<Entry> {
        if self.pinned.as_ref() == Some(resource) {
            self.pinned = None;
        }
        if self.pinned_aux.as_ref() == Some(resource) {
            self.pinned_aux = None;
        }
        self.protected.remove(resource);
        self.revisit_protected.remove(resource);
        self.revisit_order.retain(|key| key != resource);
        self.order.retain(|key| key != resource);
        self.pending_bytes.retain(|key| key != resource);
        let entry = self.entries.remove(resource)?;
        self.bytes = self.bytes.saturating_sub(entry.bytes);
        Some(entry)
    }

    /// 钉住当前预览正在显示的原图：同一时刻只保留一张，其余条目仍受预算约束。
    /// 不在此处移除旧钉住条目——切换时旧图由 `release` 或后续 LRU 淘汰释放。
    pub(crate) fn pin_visible(&mut self, resource: &Resource) {
        if self.pinned.as_ref() == Some(resource) {
            return;
        }
        if let Some(old) = self.pinned.take()
            && self.entries.contains_key(&old)
            && !self.order.contains(&old)
            && self.pinned_aux.as_ref() != Some(&old)
        {
            // 旧可见原图退回普通 LRU：先放队首，下一次 trim 优先释放。
            self.order.push_front(old);
        }
        if self.pinned_aux.as_ref() == Some(resource) {
            self.pinned_aux = None;
        }
        self.order.retain(|key| key != resource);
        self.pinned = Some(resource.clone());
    }

    /// 解除当前预览主图的钉住保护：钉住项退回普通 LRU（放队首，下一次裁剪优先释放），
    /// 预算记账保持原样，等待后续 load/trim 按真实水位回收。
    pub(crate) fn unpin_visible(&mut self) {
        if let Some(old) = self.pinned.take()
            && self.entries.contains_key(&old)
            && !self.order.contains(&old)
            && self.pinned_aux.as_ref() != Some(&old)
        {
            self.order.push_front(old);
        }
    }

    /// 暂留切图淡出中的旧图：在 97ms 淡出完成前不参与 LRU 淘汰；
    /// `None` 或换到另一张时立刻解除旧暂留（旧条目回普通 LRU，由调用方按完成时机释放）。
    pub(crate) fn retain_transient(&mut self, resource: Option<&Resource>) {
        if self.pinned_aux.as_ref() == resource {
            return;
        }
        if let Some(old) = self.pinned_aux.take()
            && self.entries.contains_key(&old)
            && !self.order.contains(&old)
            && self.pinned.as_ref() != Some(&old)
        {
            self.order.push_front(old);
        }
        if let Some(resource) = resource
            && self.pinned.as_ref() != Some(resource)
        {
            self.order.retain(|key| key != resource);
            self.pinned_aux = Some(resource.clone());
        }
    }

    /// 钉住一张超预算大图；返回被替换掉的旧超大图（由调用方释放）。
    fn pin(&mut self, resource: &Resource) -> Option<Entry> {
        if self.pinned.as_ref() == Some(resource) {
            return None;
        }
        let previous = self.pinned.take().and_then(|old| self.remove_entry(&old));
        self.order.retain(|key| key != resource);
        self.pinned_aux.take_if(|aux| aux == resource);
        self.pinned = Some(resource.clone());
        previous
    }

    fn is_oversize_entry(&self, resource: &Resource) -> bool {
        self.entries
            .get(resource)
            .is_some_and(|entry| entry.bytes > self.budget)
    }

    fn pinned_bytes(&self) -> usize {
        let primary = self
            .pinned
            .as_ref()
            .and_then(|resource| self.entries.get(resource))
            .map_or(0, |entry| entry.bytes);
        let aux = self
            .pinned_aux
            .as_ref()
            .filter(|resource| self.pinned.as_ref() != Some(*resource))
            .and_then(|resource| self.entries.get(resource))
            .map_or(0, |entry| entry.bytes);
        primary.saturating_add(aux)
    }

    #[cfg(test)]
    fn should_evict(&self) -> bool {
        let evictable = self.bytes.saturating_sub(self.pinned_bytes());
        should_evict(evictable, self.order.len(), self.budget, self.entry_cap)
    }

    /// 解码后位图的字节数（BGRA，4 字节/像素，多帧求和）。
    fn estimate(image: &RenderImage) -> usize {
        (0..image.frame_count()).fold(0usize, |sum, frame| {
            let size = image.size(frame);
            let w = size.width.0.max(0) as usize;
            let h = size.height.0.max(0) as usize;
            sum.saturating_add(w.saturating_mul(h).saturating_mul(4))
        })
    }

    /// 立刻释放一个资源（灯箱关闭/切图时调用），返回是否命中缓存。
    pub(crate) fn release(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(entry) = self.remove_entry(resource) else {
            return false;
        };
        drop_entry_image(entry, window, cx);
        true
    }

    /// 核对尚未完成异步解码的条目：一旦解码完成就按真实位图字节数补记账。
    ///
    /// 图片滚出视口后可能再也没有下一次 `load`，若只在 `load` 命中时补记，
    /// 这些已解码的 `RenderImage` 会永久停在 `bytes == 0`，使预算形同虚设。
    fn reconcile_pending(&mut self) -> Vec<Entry> {
        if self.pending_bytes.is_empty() {
            return Vec::new();
        }
        let mut replaced = Vec::new();
        let mut still_loading = Vec::new();
        let pending = std::mem::take(&mut self.pending_bytes);
        for resource in pending {
            let Some(entry) = self.entries.get(&resource) else {
                continue;
            };
            if entry.bytes > 0 {
                continue;
            }
            let decoded = Self::poll_decoded(entry);
            match decoded {
                Some(Some(bytes)) => {
                    if bytes > 0 {
                        if let Some(entry) = self.entries.get_mut(&resource) {
                            entry.bytes = bytes;
                        }
                        self.bytes = self.bytes.saturating_add(bytes);
                        // 异步解码完成时同样要补做超大图钉住：否则其他条目随后的
                        // load 会先把它计入预算，再按普通 LRU 把这张大图当最旧项淘汰。
                        if bytes > self.budget && !self.is_pinned(&resource)
                            && let Some(previous) = self.pin(&resource)
                        {
                            replaced.push(previous);
                        }
                    }
                }
                Some(None) => {
                    // 解码失败：没有可记账的位图字节。
                }
                None => still_loading.push(resource),
            }
        }
        self.pending_bytes = still_loading;
        replaced
    }

    /// 读取条目当前的解码完成状态：
    /// `None` 表示仍在解码，`Some(None)` 表示解码失败，`Some(Some(bytes))` 表示已完成。
    fn poll_decoded(entry: &Entry) -> Option<Option<usize>> {
        #[cfg(test)]
        if let Some(bytes) = entry.test_decoded_bytes {
            return Some(Some(bytes));
        }
        let item = entry.item.as_ref()?;
        match item.get() {
            None => None,
            Some(Err(_)) => Some(None),
            Some(Ok(image)) => Some(Some(Self::estimate(&image))),
        }
    }

    /// 只读查询某资源的解码就绪态：不触发加载、不订阅通知、不刷新 LRU。
    pub(crate) fn image_readiness(&self, resource: &Resource) -> ImageReadiness {
        let Some(entry) = self.entries.get(resource) else {
            return ImageReadiness::Missing;
        };
        #[cfg(test)]
        {
            if entry.test_failed {
                return ImageReadiness::Failed;
            }
            if let Some(image) = &entry.test_ready_image {
                return ImageReadiness::Ready(image.clone());
            }
        }
        let Some(item) = entry.item.as_ref() else {
            return if entry.bytes == 0 {
                ImageReadiness::Pending
            } else {
                ImageReadiness::Missing
            };
        };
        match item.get() {
            None => ImageReadiness::Pending,
            Some(Err(_)) => ImageReadiness::Failed,
            Some(Ok(image)) => ImageReadiness::Ready(image),
        }
    }

    /// 按路径只读查询位图就绪态。
    pub(crate) fn readiness_for_path(&self, path: &std::path::Path) -> ImageReadiness {
        self.image_readiness(&Resource::from(path.to_path_buf()))
    }

    /// 按路径返回可直接同步绘制/复用的就绪位图句柄；未就绪返回 `None`。
    pub(crate) fn ready_image(
        &self,
        path: &std::path::Path,
    ) -> Option<Arc<RenderImage>> {
        match self.readiness_for_path(path) {
            ImageReadiness::Ready(image) => Some(image),
            _ => None,
        }
    }

    /// 缩略图显示计划：热图当帧直出、冷路径保留底色、同图旧位图可继续过渡。
    pub(crate) fn thumb_presentation(
        &self,
        current: Option<&std::path::Path>,
        previous: Option<&std::path::Path>,
    ) -> ThumbPresentation {
        let Some(current_path) = current else {
            return ThumbPresentation {
                show_backdrop: true,
                current_ready: false,
                current_image: None,
                fallback_image: None,
            };
        };
        match self.readiness_for_path(current_path) {
            ImageReadiness::Ready(image) => ThumbPresentation {
                show_backdrop: false,
                current_ready: true,
                current_image: Some(image),
                fallback_image: None,
            },
            ImageReadiness::Pending | ImageReadiness::Missing => {
                let fallback_image = previous
                    .filter(|old| *old != current_path)
                    .and_then(|old| self.ready_image(old));
                ThumbPresentation {
                    show_backdrop: true,
                    current_ready: false,
                    current_image: None,
                    fallback_image,
                }
            }
            ImageReadiness::Failed => ThumbPresentation {
                show_backdrop: true,
                current_ready: false,
                current_image: None,
                fallback_image: None,
            },
        }
    }

    /// 登记当前活动表面可见缩略图保留区（整体替换上次集合；调用方保证条数有界）。
    pub(crate) fn set_protected_paths(&mut self, paths: Vec<std::path::PathBuf>) {
        self.protected = paths.into_iter().map(Resource::from).collect();
    }

    /// 登记 Gallery 回访保留集（条数有界去重，优先级低于活动可见集、高于普通 LRU）。
    pub(crate) fn set_revisit_protected_paths(&mut self, paths: Vec<std::path::PathBuf>) {
        let mut set = HashSet::new();
        let mut order = VecDeque::new();
        for path in paths {
            if set.len() >= GALLERY_REVISIT_MAX_ENTRIES {
                break;
            }
            let resource = Resource::from(path);
            if set.insert(resource.clone()) {
                order.push_back(resource);
            }
        }
        self.revisit_protected = set;
        self.revisit_order = order;
    }

    /// 同时提交当前活动可见集与 Gallery 回访保留集到主池。
    pub(crate) fn apply_protection_tiers(
        &mut self,
        active_paths: Vec<std::path::PathBuf>,
        revisit_paths: Vec<std::path::PathBuf>,
    ) {
        self.set_protected_paths(active_paths);
        self.set_revisit_protected_paths(revisit_paths);
    }

    /// 源文件版本/路径失效时清理保护键（条目本身按 LRU/显式释放回收）。
    pub(crate) fn forget_protection_paths(&mut self, paths: &[std::path::PathBuf]) {
        for path in paths {
            let resource = Resource::from(path.clone());
            self.protected.remove(&resource);
            self.revisit_protected.remove(&resource);
            self.revisit_order.retain(|key| key != &resource);
        }
    }

    pub(crate) fn clear_revisit_protected_paths(&mut self) {
        self.revisit_protected.clear();
        self.revisit_order.clear();
    }

    /// 当前仍驻留缓存的回访保留路径（冷缩后同步清理上层过期键）。
    pub(crate) fn revisit_paths_present(&self) -> Vec<std::path::PathBuf> {
        self.revisit_order
            .iter()
            .filter(|resource| {
                self.entries.contains_key(*resource) && !self.is_pinned(resource)
            })
            .filter_map(|resource| match resource {
                Resource::Path(path) => Some(path.to_path_buf()),
                _ => None,
            })
            .collect()
    }

    fn revisit_usage(&self) -> (usize, usize) {
        let mut len = 0usize;
        let mut bytes = 0usize;
        for resource in &self.revisit_order {
            if self.protected.contains(resource)
                || self.is_pinned(resource)
                || !self.order.contains(resource)
            {
                continue;
            }
            if let Some(entry) = self.entries.get(resource) {
                len += 1;
                bytes = bytes.saturating_add(entry.bytes);
            }
        }
        (len, bytes)
    }

    fn revisit_over_quota(&self) -> bool {
        let (len, bytes) = self.revisit_usage();
        len > GALLERY_REVISIT_MAX_ENTRIES || bytes > GALLERY_REVISIT_MAX_BYTES
    }

    fn prune_revisit_to_entries(&mut self) {
        self.revisit_protected
            .retain(|resource| self.entries.contains_key(resource));
        self.revisit_order
            .retain(|resource| self.entries.contains_key(resource));
    }

    /// 在指定水位下按优先级淘汰：
    /// 普通 LRU → Gallery 回访保留（有界配额）→ 活动可见集（最后兜底，总预算仍严守）。
    fn take_evictions_to(
        &mut self,
        budget: usize,
        entry_cap: usize,
        respect_protected: bool,
    ) -> Vec<Entry> {
        let mut evicted = Vec::new();
        // 正常滚动时每次淘汰都是常数级；上限保护避免异常输入下的长时间循环。
        let mut guard = self.entries.len().saturating_mul(2) + 16;
        while guard > 0 {
            guard -= 1;
            let evictable = self.bytes.saturating_sub(self.pinned_bytes());
            let total_due = should_evict(evictable, self.order.len(), budget, entry_cap);
            let revisit_due = respect_protected && self.revisit_over_quota();
            if !total_due && !revisit_due {
                break;
            }
            let victim = if !respect_protected {
                self.order.front().cloned()
            } else if total_due {
                self.order
                    .iter()
                    .find(|resource| {
                        !self.protected.contains(*resource)
                            && !self.revisit_protected.contains(*resource)
                    })
                    .cloned()
                    .or_else(|| {
                        self.revisit_order
                            .iter()
                            .find(|resource| {
                                self.order.contains(*resource)
                                    && !self.protected.contains(*resource)
                            })
                            .cloned()
                    })
                    .or_else(|| self.order.front().cloned())
            } else {
                self.revisit_order
                    .iter()
                    .find(|resource| {
                        self.order.contains(*resource)
                            && !self.protected.contains(*resource)
                    })
                    .cloned()
            };
            let Some(resource) = victim else {
                break;
            };
            let was_protected = respect_protected
                && (self.protected.contains(&resource)
                    || self.revisit_protected.contains(&resource));
            if let Some(entry) = self.remove_entry(&resource) {
                self.evictions_total = self.evictions_total.saturating_add(1);
                if was_protected {
                    self.protected_evictions_total =
                        self.protected_evictions_total.saturating_add(1);
                }
                evicted.push(entry);
            } else {
                break;
            }
        }
        evicted
    }

    /// 按预算淘汰普通条目（钉住的大图不参与），返回被移除的条目交给调用方释放。
    fn take_evictions(&mut self) -> Vec<Entry> {
        let mut evicted = self.reconcile_pending();
        evicted.extend(self.take_evictions_to(self.budget, self.entry_cap, true));
        evicted
    }

    /// 温和平滑收缩冷缓存（切后台 / 最小化 30 秒后调用）：保留钉住的大图与最近使用的
    /// 视口条目，把其余冷条目压到低水位。返回释放的条目数。
    pub(crate) fn shrink_cold(&mut self, window: &mut Window, cx: &mut App) -> usize {
        let evicted = self.take_cold_evictions();
        let count = evicted.len();
        for entry in evicted {
            drop_entry_image(entry, window, cx);
        }
        count
    }

    fn take_cold_evictions(&mut self) -> Vec<Entry> {
        let mut evicted = self.reconcile_pending();
        let budget = COLD_SHRINK_BUDGET_BYTES.min(self.budget);
        let cap = COLD_SHRINK_ENTRY_CAP.min(self.entry_cap);
        // 后台长闲置冷收缩按真实低水位回收，不豁免保留区（但仍保留钉住的当前大图）。
        evicted.extend(self.take_evictions_to(budget, cap, false));
        self.prune_revisit_to_entries();
        evicted
    }

    fn trim(&mut self, window: &mut Window, cx: &mut App) {
        for entry in self.take_evictions() {
            drop_entry_image(entry, window, cx);
        }
    }

    /// 仅 devtools 诊断快照：当前水位与保护项被迫淘汰累计次数。
    #[cfg(feature = "devtools")]
    pub(crate) fn debug_metrics(&self) -> serde_json::Value {
        serde_json::json!({
            "entries": self.entries.len(),
            "bytes": self.bytes,
            "budget": self.budget,
            "entry_cap": self.entry_cap,
            "protected": self.protected.len(),
            "revisit_protected": self.revisit_protected.len(),
            "pinned": self.pinned.is_some(),
            "pending": self.pending_bytes.len(),
            "evictions_total": self.evictions_total,
            "protected_evictions_total": self.protected_evictions_total,
        })
    }
}

impl ImageCache for BudgetedImageCache {
    fn load(
        &mut self,
        resource: &Resource,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let mut replaced = self.reconcile_pending();
        let loaded = if let Some(entry) = self.entries.get_mut(resource) {
            let loaded = entry.item.as_ref().and_then(|item| item.use_image(window));
            if entry.bytes == 0
                && let Some(Ok(image)) = &loaded
            {
                entry.bytes = Self::estimate(image);
                self.bytes = self.bytes.saturating_add(entry.bytes);
            }
            loaded
        } else {
            let item = ImageCacheItem::new(resource, cx);
            let loaded = item.use_image(window);
            let bytes = match &loaded {
                Some(Ok(image)) => Self::estimate(image),
                _ => 0,
            };
            self.bytes = self.bytes.saturating_add(bytes);
            self.entries.insert(
                resource.clone(),
                Entry {
                    item: Some(item),
                    bytes,
                    #[cfg(test)]
                    test_decoded_bytes: None,
                    #[cfg(test)]
                    test_ready_image: None,
                    #[cfg(test)]
                    test_failed: false,
                },
            );
            if bytes == 0 {
                self.pending_bytes.push(resource.clone());
            }
            loaded
        };

        if self.is_oversize_entry(resource) {
            if !self.is_pinned(resource)
                && let Some(previous) = self.pin(resource)
            {
                replaced.push(previous);
            }
        } else {
            self.touch(resource);
        }
        for entry in replaced {
            drop_entry_image(entry, window, cx);
        }
        self.trim(window, cx);
        loaded
    }
}

/// 是否需要继续淘汰：可淘汰字节超出预算，或可淘汰条目超出上限。
/// 钉住的超大图不在可淘汰集合里，不计入这两个数。
fn should_evict(
    evictable_bytes: usize,
    evictable_len: usize,
    budget: usize,
    entry_cap: usize,
) -> bool {
    (evictable_bytes > budget && evictable_len > 0) || evictable_len > entry_cap
}

#[cfg(test)]
#[path = "../tests/unit/image_cache_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "../tests/unit/v018_flash_surgery_tests.rs"]
mod v018_flash_surgery_tests;
