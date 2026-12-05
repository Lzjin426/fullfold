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

/// 图片缓存默认字节预算：图库/预览共用。
///
/// 解码后的 RGBA 位图与 GPU 图集常驻各占一份，因此预算按「一屏缩略图像素」的
/// 两倍估算：112 MB ≈ 160 张 512 px 缩略图，实测图库 4,884 张连续滚动峰值约 0.5 GB。
pub(crate) const IMAGE_BUDGET_BYTES: usize = 112 * 1024 * 1024;
/// 条目上限兜底：极小缩略图也不允许无限增长。
pub(crate) const IMAGE_ENTRY_CAP: usize = 640;

struct Entry {
    item: ImageCacheItem,
    bytes: usize,
}

/// 按字节预算淘汰的图片缓存。
pub(crate) struct BudgetedImageCache {
    entries: HashMap<Resource, Entry>,
    /// 队首最久未使用，队尾最近使用。
    order: VecDeque<Resource>,
    bytes: usize,
    budget: usize,
    entry_cap: usize,
    /// 统计：累计淘汰数量，便于基准/诊断。
    evicted: u64,
}

impl BudgetedImageCache {
    pub(crate) fn new(budget: usize) -> Self {
        Self::with_limits(budget, IMAGE_ENTRY_CAP)
    }

    pub(crate) fn with_limits(budget: usize, entry_cap: usize) -> Self {
        Self {
            entries: HashMap::new(),
            order: VecDeque::new(),
            bytes: 0,
            budget,
            entry_cap: entry_cap.max(1),
            evicted: 0,
        }
    }

    pub(crate) fn budget(&self) -> usize {
        self.budget
    }

    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub(crate) fn evicted(&self) -> u64 {
        self.evicted
    }

    fn touch(&mut self, resource: &Resource) {
        if let Some(pos) = self.order.iter().position(|k| k == resource) {
            self.order.remove(pos);
        }
        self.order.push_back(resource.clone());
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

    fn should_evict(&self) -> bool {
        should_evict(self.bytes, self.entries.len(), self.budget, self.entry_cap)
    }

    /// 立刻释放一个资源（灯箱关闭/切图时调用），返回是否命中缓存。
    pub(crate) fn release(&mut self, resource: &Resource, window: &mut Window, cx: &mut App) -> bool {
        let Some(entry) = self.entries.remove(resource) else {
            return false;
        };
        self.bytes = self.bytes.saturating_sub(entry.bytes);
        self.order.retain(|key| key != resource);
        self.evicted = self.evicted.saturating_add(1);
        if let Some(Ok(image)) = entry.item.get() {
            cx.drop_image(image, Some(window));
        }
        true
    }

    fn trim(&mut self, window: &mut Window, cx: &mut App) {
        // 正常滚动时每次淘汰都是常数级；上限保护避免异常输入下的长时间循环。
        let mut guard = self.entries.len().saturating_mul(2) + 8;
        while self.should_evict() && guard > 0 {
            guard -= 1;
            let Some(resource) = self.order.pop_front() else {
                break;
            };
            let Some(entry) = self.entries.remove(&resource) else {
                continue;
            };
            self.bytes = self.bytes.saturating_sub(entry.bytes);
            self.evicted = self.evicted.saturating_add(1);
            if let Some(Ok(image)) = entry.item.get() {
                cx.drop_image(image, Some(window));
            }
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
        if let Some(entry) = self.entries.get_mut(resource) {
            let loaded = entry.item.use_image(window);
            if entry.bytes == 0 {
                if let Some(Ok(image)) = &loaded {
                    entry.bytes = Self::estimate(image);
                    self.bytes = self.bytes.saturating_add(entry.bytes);
                }
            }
            self.touch(resource);
            self.trim(window, cx);
            return loaded;
        }

        let item = ImageCacheItem::new(resource, cx);
        let loaded = item.use_image(window);
        let bytes = match &loaded {
            Some(Ok(image)) => Self::estimate(image),
            _ => 0,
        };
        self.bytes = self.bytes.saturating_add(bytes);
        self.entries.insert(resource.clone(), Entry { item, bytes });
        self.touch(resource);
        self.trim(window, cx);
        loaded
    }
}

/// 是否需要继续淘汰：超出字节预算（至少保留一个条目）或超出条目上限。
fn should_evict(bytes: usize, len: usize, budget: usize, entry_cap: usize) -> bool {
    (bytes > budget && len > 1) || len > entry_cap
}

#[cfg(test)]
mod tests {
    // 注意：父模块 `use gpui_kit::*` 会引入 gpui 的 `test` 宏，遮蔽内置 `#[test]`。
    // 因此测试模块不使用 `use super::*`，全部走 `super::` 限定路径。
    #[test]
    fn byte_budget_keeps_at_least_one_entry() {
        assert!(!super::should_evict(0, 0, 8, 16));
        assert!(!super::should_evict(8, 1, 8, 16));
        assert!(super::should_evict(9, 2, 8, 16));
        // 单张超大图无法被自身预算容纳时仍保留，避免当前帧反复解码。
        assert!(!super::should_evict(4096, 1, 8, 16));
    }

    #[test]
    fn entry_cap_is_enforced() {
        assert!(super::should_evict(0, 3, usize::MAX, 2));
        assert!(!super::should_evict(0, 2, usize::MAX, 2));
        let cache = super::BudgetedImageCache::with_limits(usize::MAX, 2);
        assert_eq!(cache.entry_cap, 2);
        assert!(cache.is_empty());
    }
}
