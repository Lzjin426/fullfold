//! Library thumbnail and original-file caches.

use std::collections::VecDeque;

use crate::*;

/// 窗口失焦 / 最小化持续多久后触发一次温和冷缓存收缩。
pub(crate) const COLD_SHRINK_DELAY: Duration = Duration::from_secs(30);

/// 后台冷缓存收缩计时器（纯状态机，便于单测覆盖 30s 触发、回前台取消与重复触发）。
#[derive(Default)]
pub(crate) struct ColdShrinkState {
    inactive_since: Option<Instant>,
    generation: u64,
}

impl ColdShrinkState {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// 窗口回到前台：取消未到期的收缩计时。
    pub(crate) fn on_active(&mut self) {
        if self.inactive_since.take().is_some() {
            self.generation = self.generation.wrapping_add(1);
        }
    }

    /// 窗口失焦 / 最小化：首次进入后台时启动 30 秒计时，返回本次计时代际。
    /// 已处于后台时重复事件不重置计时，也不重复派发任务。
    pub(crate) fn on_inactive(&mut self, now: Instant) -> Option<u64> {
        if self.inactive_since.is_some() {
            return None;
        }
        self.inactive_since = Some(now);
        self.generation = self.generation.wrapping_add(1);
        Some(self.generation)
    }

    /// 当前后台时长是否已满 30 秒。
    pub(crate) fn should_shrink(&self, now: Instant) -> bool {
        self.inactive_since
            .is_some_and(|since| now.saturating_duration_since(since) >= COLD_SHRINK_DELAY)
    }

    /// 定时器到期：代际仍匹配且确已满 30 秒才允许执行一次，执行后消费本次后台态。
    pub(crate) fn complete_if_due(&mut self, generation: u64, now: Instant) -> bool {
        if generation != self.generation || !self.should_shrink(now) {
            return false;
        }
        self.inactive_since = None;
        self.generation = self.generation.wrapping_add(1);
        true
    }
}

pub(crate) struct LibraryState {
    pub(crate) thumbs: ThumbCache,
    /// 列表 / 网格 / 剪藏封面 / 检查器缩略图共用的有界图片缓存（按字节 LRU，淘汰时释放纹理）。
    pub(crate) image_cache: Entity<image_cache::BudgetedImageCache>,
    /// 阅读器正文 / 小红书图集 / 详情灯箱 / 预览大图共用的独立有界缓存，
    /// 与列表缩略图缓存隔离，避免右侧大图把左侧剪藏封面挤出显存。
    pub(crate) reader_image_cache: Entity<image_cache::BudgetedImageCache>,
    /// 灯箱关闭/切图/阅读器换文后待释放的图片资源（属于阅读器缓存），
    /// 统一在 `tick_animations` 里用 window 释放。
    pub(crate) pending_image_releases: Vec<PathBuf>,
    /// QuickLook 定格背景纹理：替换/清空时先入队，tick 中用 window 统一 drop。
    pub(crate) pending_backdrop_releases: Vec<Arc<gpui_kit::RenderImage>>,
    pub(crate) orig_cache: HashMap<ItemId, PathBuf>,
    pub(crate) orig_pending: HashSet<ItemId>,
    /// 原图取回失败的条目与原因；命中后不再每帧重发后台任务。
    pub(crate) orig_failed: HashMap<ItemId, String>,
    /// 切后台 / 最小化 30 秒后的温和冷缓存收缩计时状态。
    pub(crate) cold_shrink: ColdShrinkState,
    /// 切空间后延迟到新空间首帧 rows 稳定再释放的旧空间图片路径。
    pub(crate) deferred_image_releases: Vec<PathBuf>,
    /// 当前资料库代际：换库递增，回访保留集/迟到结果只认当前代际。
    pub(crate) library_generation: u64,
    /// 当前可见表面与主图库回访保留集状态机。
    pub(crate) image_surface: super::image_surface::ImageSurfaceState,
    /// 上一帧稳定下来的 Gallery 512 缩略图路径（有界）：切到剪藏浏览时作为缓存保留区。
    pub(crate) gallery_protected_paths: VecDeque<PathBuf>,
    /// 当前帧渲染过程中收集到的 Gallery 缩略图路径，帧首汇总去重为保留区。
    pub(crate) gallery_frame_paths: Vec<PathBuf>,
    /// 保留区有变化待同步给图片缓存。
    pub(crate) gallery_protection_dirty: bool,
}

impl LibraryState {
    /// 换库时清空内存缩略图路径 / 失败状态与已解码图片缓存（含快看、阅读器、
    /// 剪藏配图共用的 `BudgetedImageCache`），并清掉在飞释放队列；下一帧按需重建。
    pub(crate) fn clear_derived_images(&mut self, window: &mut Window, cx: &mut Context<AppView>) {
        self.library_generation = self.library_generation.wrapping_add(1).max(1);
        self.thumbs.clear();
        self.pending_image_releases.clear();
        self.deferred_image_releases.clear();
        self.image_surface.clear_for_library();
        self.gallery_protected_paths.clear();
        self.gallery_frame_paths.clear();
        self.gallery_protection_dirty = false;
        self.image_cache
            .update(cx, |cache, cx| cache.clear(window, cx));
        self.reader_image_cache
            .update(cx, |cache, cx| cache.clear(window, cx));
    }

    /// Clear only caches previously reset on a library switch.
    pub(crate) fn reset_for_library(&mut self, window: &mut Window, cx: &mut Context<AppView>) {
        self.clear_derived_images(window, cx);
        self.orig_cache.clear();
        self.orig_pending.clear();
        self.orig_failed.clear();
        self.cold_shrink = ColdShrinkState::new();
    }
}

#[cfg(test)]
#[path = "../../tests/unit/cold_cache_tests.rs"]
mod tests;
