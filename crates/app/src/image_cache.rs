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

struct Entry {
    /// 仅测试构造的假条目为 `None`（不持有 GPUI 图片句柄）。
    item: Option<ImageCacheItem>,
    bytes: usize,
    /// 测试专用：模拟异步解码完成后的真实字节数（`None` 表示仍在解码）。
    #[cfg(test)]
    test_decoded_bytes: Option<usize>,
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
    /// 保留条目从主预算内划出额度（其余条目按 `budget - protected_bytes` 淘汰），
    /// 总数与总字节仍受主预算/条目上限约束（最多 64 张 512 缩略图，≤桌面 72 MB）。
    protected: HashSet<Resource>,
    /// 已插入但尚未完成异步解码（`bytes == 0`）的资源；每次加载/淘汰前核对完成态并补记账，
    /// 避免滚走后解码完成却始终按 0 字节计入预算。
    pending_bytes: Vec<Resource>,
    bytes: usize,
    budget: usize,
    entry_cap: usize,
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
            pending_bytes: Vec::new(),
            bytes: 0,
            budget,
            entry_cap: entry_cap.max(1),
        }
    }

    /// 取出并归还全部条目与预算记账（调用方负责释放纹理），用于清空缓存 / 切换图库。
    fn drain_for_clear(&mut self) -> Vec<Entry> {
        self.order.clear();
        self.pinned = None;
        self.pinned_aux = None;
        self.protected.clear();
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

    /// 登记可见 Gallery 缩略图保留区（整体替换上次集合；调用方保证条数有界）。
    pub(crate) fn set_protected_paths(&mut self, paths: Vec<std::path::PathBuf>) {
        self.protected = paths.into_iter().map(Resource::from).collect();
    }

    /// 指定水位下是否仍需淘汰：保留区条目不参与可淘汰字节/条数统计。
    fn eviction_due(&self, budget: usize, entry_cap: usize, respect_protected: bool) -> bool {
        if !respect_protected || self.protected.is_empty() {
            let evictable = self.bytes.saturating_sub(self.pinned_bytes());
            return should_evict(evictable, self.order.len(), budget, entry_cap);
        }
        let mut evictable_bytes = 0usize;
        let mut evictable_len = 0usize;
        let mut protected_bytes = 0usize;
        let mut protected_len = 0usize;
        for resource in &self.order {
            if self.is_pinned(resource) {
                continue;
            }
            let bytes = self.entries.get(resource).map_or(0, |entry| entry.bytes);
            if self.protected.contains(resource) {
                protected_len += 1;
                protected_bytes = protected_bytes.saturating_add(bytes);
                continue;
            }
            evictable_len += 1;
            evictable_bytes = evictable_bytes.saturating_add(bytes);
        }
        let effective_budget = budget.saturating_sub(protected_bytes);
        let effective_cap = entry_cap.saturating_sub(protected_len);
        should_evict(evictable_bytes, evictable_len, effective_budget, effective_cap)
    }

    /// 在指定水位下按 LRU 淘汰普通条目（钉住的大图与保留区不参与）。
    fn take_evictions_to(
        &mut self,
        budget: usize,
        entry_cap: usize,
        respect_protected: bool,
    ) -> Vec<Entry> {
        let mut evicted = Vec::new();
        // 正常滚动时每次淘汰都是常数级；上限保护避免异常输入下的长时间循环。
        let mut guard = self.entries.len().saturating_mul(2) + 8;
        while guard > 0 {
            guard -= 1;
            if !self.eviction_due(budget, entry_cap, respect_protected) {
                break;
            }
            let Some(pos) = self.order.iter().position(|resource| {
                !(respect_protected && self.protected.contains(resource))
            }) else {
                break;
            };
            let Some(resource) = self.order.remove(pos) else {
                break;
            };
            if let Some(entry) = self.remove_entry(&resource) {
                evicted.push(entry);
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
        evicted
    }

    fn trim(&mut self, window: &mut Window, cx: &mut App) {
        for entry in self.take_evictions() {
            drop_entry_image(entry, window, cx);
        }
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
