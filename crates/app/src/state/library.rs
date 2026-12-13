//! Library thumbnail and original-file caches.

use crate::*;

pub(crate) struct LibraryState {
    pub(crate) thumbs: ThumbCache,
    /// 图库/预览共用的有界图片缓存（按字节 LRU，淘汰时释放纹理）。
    pub(crate) image_cache: Entity<image_cache::BudgetedImageCache>,
    /// 灯箱关闭/切图后待释放的图片资源，统一在 `tick_animations` 里用 window 释放。
    pub(crate) pending_image_releases: Vec<PathBuf>,
    /// QuickLook 定格背景纹理：替换/清空时先入队，tick 中用 window 统一 drop。
    pub(crate) pending_backdrop_releases: Vec<Arc<gpui_kit::RenderImage>>,
    pub(crate) orig_cache: HashMap<ItemId, PathBuf>,
    pub(crate) orig_pending: HashSet<ItemId>,
    /// 原图取回失败的条目与原因；命中后不再每帧重发后台任务。
    pub(crate) orig_failed: HashMap<ItemId, String>,
}

impl LibraryState {
    /// Clear only caches previously reset on a library switch.
    pub(crate) fn reset_for_library(&mut self, window: &mut Window, cx: &mut Context<AppView>) {
        self.thumbs.clear();
        self.image_cache
            .update(cx, |cache, cx| cache.clear(window, cx));
        self.pending_image_releases.clear();
        self.orig_cache.clear();
        self.orig_pending.clear();
        self.orig_failed.clear();
    }
}
