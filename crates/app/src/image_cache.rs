//! 有界图片缓存：按解码后字节数做 LRU，淘汰时同步释放 GPU 纹理。
//!
//! GPUI 的全局资产缓存（`App::asset_entry`）会一直保留已解码的 `RenderImage`，
//! 只在显式 `remove_asset` 时移除。万级图库连续滚动会因此把每张 512 px 缩略图
//! 的 RGBA 位图与纹理都留在进程里，内存峰值可以到 GB 级。这里提供
//! `ImageCache` 的一个有界实现：超过字节预算或条目上限时按最久未使用顺序淘汰，
//! 并对被淘汰的图片调用 `App::drop_image`，让纹理从所有窗口的 sprite atlas 移除。

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use gpui_kit::*;

/// 网页演示版专属预算（wasm）：360 px 列表缩略图 + 浏览器单标签页，28 MB 封顶。
#[cfg(any(target_family = "wasm", test))]
pub(crate) const WEB_IMAGE_BUDGET_BYTES: usize = 28 * 1024 * 1024;
/// 网页演示版条目上限（wasm）：96 条 ≈ 首屏 + 前后两屏缩略图。
#[cfg(any(target_family = "wasm", test))]
pub(crate) const WEB_IMAGE_ENTRY_CAP: usize = 96;

/// 图片缓存默认字节预算：图库/预览共用。
///
/// 解码后的 RGBA 位图与 GPU 图集常驻各占一份，因此预算按「一屏缩略图像素」的
/// 两倍估算：112 MB ≈ 160 张 512 px 缩略图，实测图库 4,884 张连续滚动峰值约 0.5 GB。
/// 网页演示版是浏览器单线程 + 单标签页：360 px 列表缩略图 + 28 MB 预算即可覆盖
/// 首屏与相邻带，淘汰时同样立刻 `drop_image`，内存峰值不再随滚动无限上涨。
#[cfg(target_family = "wasm")]
pub(crate) const IMAGE_BUDGET_BYTES: usize = WEB_IMAGE_BUDGET_BYTES;
#[cfg(not(target_family = "wasm"))]
pub(crate) const IMAGE_BUDGET_BYTES: usize = 112 * 1024 * 1024;
/// 条目上限兜底：极小缩略图也不允许无限增长；网页版 96，桌面端保持 640。
#[cfg(target_family = "wasm")]
pub(crate) const IMAGE_ENTRY_CAP: usize = WEB_IMAGE_ENTRY_CAP;
#[cfg(not(target_family = "wasm"))]
pub(crate) const IMAGE_ENTRY_CAP: usize = 640;

struct Entry {
    /// 仅测试构造的假条目为 `None`（不持有 GPUI 图片句柄）。
    item: Option<ImageCacheItem>,
    bytes: usize,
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
    /// 单张解码后就超过整体预算的大图（如 46 MP 原图约 178 MB）。它无法与任何
    /// 其他条目同时装进预算：若参与 LRU 淘汰，其他缩略图一加载就会把它挤出缓存，
    /// 每帧都触发整图重新解码，预览大图时主图反复消失、整页闪动。这里把它钉住，
    /// 预算只约束其余条目；显式 `release`（关闭预览/切图）或更新的大图到来时替换。
    pinned: Option<Resource>,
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
            bytes: 0,
            budget,
            entry_cap: entry_cap.max(1),
        }
    }

    /// 释放全部图片（切换图库时调用），避免旧库纹理与位图滞留。
    pub(crate) fn clear(&mut self, window: &mut Window, cx: &mut App) {
        for (_, entry) in self.entries.drain() {
            drop_entry_image(entry, window, cx);
        }
        self.order.clear();
        self.pinned = None;
        self.bytes = 0;
    }

    fn touch(&mut self, resource: &Resource) {
        if self.pinned.as_ref() == Some(resource) {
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
        self.order.retain(|key| key != resource);
        let entry = self.entries.remove(resource)?;
        self.bytes = self.bytes.saturating_sub(entry.bytes);
        Some(entry)
    }

    /// 钉住一张超预算大图；返回被替换掉的旧超大图（由调用方释放）。
    fn pin(&mut self, resource: &Resource) -> Option<Entry> {
        if self.pinned.as_ref() == Some(resource) {
            return None;
        }
        let previous = self.pinned.take().and_then(|old| self.remove_entry(&old));
        self.order.retain(|key| key != resource);
        self.pinned = Some(resource.clone());
        previous
    }

    fn is_oversize_entry(&self, resource: &Resource) -> bool {
        self.entries
            .get(resource)
            .is_some_and(|entry| entry.bytes > self.budget)
    }

    fn pinned_bytes(&self) -> usize {
        self.pinned
            .as_ref()
            .and_then(|resource| self.entries.get(resource))
            .map_or(0, |entry| entry.bytes)
    }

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

    /// 按预算淘汰普通条目（钉住的大图不参与），返回被移除的条目交给调用方释放。
    fn take_evictions(&mut self) -> Vec<Entry> {
        let mut evicted = Vec::new();
        // 正常滚动时每次淘汰都是常数级；上限保护避免异常输入下的长时间循环。
        let mut guard = self.entries.len().saturating_mul(2) + 8;
        while self.should_evict() && guard > 0 {
            guard -= 1;
            let Some(resource) = self.order.pop_front() else {
                break;
            };
            if let Some(entry) = self.remove_entry(&resource) {
                evicted.push(entry);
            }
        }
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
        let mut replaced = Vec::new();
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
                },
            );
            loaded
        };

        if self.is_oversize_entry(resource) {
            if let Some(previous) = self.pin(resource) {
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
mod tests {
    use std::path::PathBuf;

    use gpui_kit::Resource;

    impl super::BudgetedImageCache {
        /// 测试专用：跳过 GPUI 图片句柄，直接按已知解码字节数插入一个条目，
        /// 走与 `load` 相同的钉住/淘汰规则。
        fn insert_fake(&mut self, path: &str, bytes: usize) -> Resource {
            let resource = Resource::from(PathBuf::from(path));
            self.entries
                .insert(resource.clone(), super::Entry { item: None, bytes });
            self.bytes = self.bytes.saturating_add(bytes);
            if self.is_oversize_entry(&resource) {
                self.pin(&resource);
            } else {
                self.touch(&resource);
            }
            self.take_evictions();
            resource
        }

        fn contains(&self, resource: &Resource) -> bool {
            self.entries.contains_key(resource)
        }

        fn pinned_resource(&self) -> Option<&Resource> {
            self.pinned.as_ref()
        }
    }

    // 注意：父模块 `use gpui_kit::*` 会引入 gpui 的 `test` 宏，遮蔽内置 `#[test]`。
    // 因此测试模块不使用 `use super::*`，全部走 `super::` 限定路径。
    #[test]
    fn byte_budget_keeps_at_least_one_entry() {
        assert!(!super::should_evict(0, 0, 8, 16));
        assert!(!super::should_evict(8, 1, 8, 16));
        assert!(super::should_evict(9, 2, 8, 16));
        // 单张超过预算的大图会被钉住、不进入可淘汰集合，由专门的用例覆盖。
        assert!(!super::should_evict(0, 0, 8, 16));
    }

    #[test]
    fn entry_cap_is_enforced() {
        assert!(super::should_evict(0, 3, usize::MAX, 2));
        assert!(!super::should_evict(0, 2, usize::MAX, 2));
        let cache = super::BudgetedImageCache::with_limits(usize::MAX, 2);
        assert_eq!(cache.entry_cap, 2);
        assert!(cache.entries.is_empty());
    }

    #[test]
    fn oversize_original_survives_later_thumbnail_loads() {
        // 46 MP 原图解码约 178 MB，超过 112 MB 整体预算：必须钉住。
        // 否则每来一张缩略图都会把它挤出缓存，预览大图时反复重解码（主图不显示）。
        let mut cache = super::BudgetedImageCache::with_limits(112 * 1024 * 1024, 640);
        let original = cache.insert_fake("/lib/original.jpg", 178 * 1024 * 1024);
        assert_eq!(cache.pinned_resource(), Some(&original));

        let thumb = cache.insert_fake("/lib/thumb-128.jpg", 64 * 1024);
        assert!(
            cache.contains(&original),
            "超大原图被缩略图挤出缓存，会导致预览每帧重新解码"
        );
        assert!(cache.contains(&thumb));
    }

    #[test]
    fn newer_oversize_replaces_older_one() {
        let mut cache = super::BudgetedImageCache::with_limits(112 * 1024 * 1024, 640);
        let first = cache.insert_fake("/lib/a.jpg", 178 * 1024 * 1024);
        let second = cache.insert_fake("/lib/b.jpg", 200 * 1024 * 1024);
        assert!(!cache.contains(&first));
        assert!(cache.contains(&second));
        assert_eq!(cache.pinned_resource(), Some(&second));
    }

    #[test]
    fn normal_entries_still_evicted_by_budget() {
        let mut cache = super::BudgetedImageCache::with_limits(100, 640);
        let a = cache.insert_fake("/lib/a.jpg", 60);
        let b = cache.insert_fake("/lib/b.jpg", 60);
        assert!(!cache.contains(&a), "普通条目仍须按 LRU 压回预算");
        assert!(cache.contains(&b));
        assert_eq!(cache.bytes, 60);
    }

    #[test]
    fn removing_pinned_entry_clears_pin() {
        let mut cache = super::BudgetedImageCache::with_limits(100, 8);
        let big = cache.insert_fake("/lib/big.jpg", 200);
        assert!(cache.remove_entry(&big).is_some());
        assert_eq!(cache.pinned_resource(), None);
        assert_eq!(cache.bytes, 0);
        assert!(!cache.should_evict());
    }

    #[test]
    fn platform_default_limits_match_target() {
        assert_eq!(super::WEB_IMAGE_BUDGET_BYTES, 28 * 1024 * 1024);
        assert_eq!(super::WEB_IMAGE_ENTRY_CAP, 96);
        #[cfg(target_family = "wasm")]
        {
            assert_eq!(super::IMAGE_BUDGET_BYTES, super::WEB_IMAGE_BUDGET_BYTES);
            assert_eq!(super::IMAGE_ENTRY_CAP, super::WEB_IMAGE_ENTRY_CAP);
        }
        #[cfg(not(target_family = "wasm"))]
        {
            assert_eq!(super::IMAGE_BUDGET_BYTES, 112 * 1024 * 1024);
            assert_eq!(super::IMAGE_ENTRY_CAP, 640);
        }
        let cache = super::BudgetedImageCache::new(super::IMAGE_BUDGET_BYTES);
        assert_eq!(cache.budget, super::IMAGE_BUDGET_BYTES);
        assert_eq!(cache.entry_cap, super::IMAGE_ENTRY_CAP);
    }

    #[test]
    fn web_budget_and_entry_cap_evict_immediately() {
        let web_budget = super::WEB_IMAGE_BUDGET_BYTES;
        let web_cap = super::WEB_IMAGE_ENTRY_CAP;
        // 条目上限 96：每张 32 KB，120 张总字节远小于 28 MB，只能靠条数淘汰。
        let mut cache = super::BudgetedImageCache::with_limits(web_budget, web_cap);
        for i in 0..120 {
            cache.insert_fake(&format!("/lib/thumb-{i}.jpg"), 32 * 1024);
        }
        assert_eq!(cache.entries.len(), web_cap);
        assert_eq!(cache.order.len(), web_cap);
        assert!(cache.bytes <= web_budget);

        // 字节预算 28 MB：96 × 384 KB = 36 MB，必须立刻淘汰到预算内。
        let mut cache = super::BudgetedImageCache::with_limits(web_budget, web_cap);
        for i in 0..web_cap {
            cache.insert_fake(&format!("/lib/full-{i}.jpg"), 384 * 1024);
        }
        assert!(cache.bytes <= web_budget);
        assert!(cache.entries.len() <= 74);
        assert_eq!(cache.entries.len(), cache.order.len());
    }
}
