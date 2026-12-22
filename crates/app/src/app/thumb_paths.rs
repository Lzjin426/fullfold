//! 缩略图路径直出与当前表面可见缩略图纹理保护。

use std::ops::Range;

use crate::*;

/// 当前可见缩略图保留区的条目上限（约 64 张 512 RGBA ≈ 45 MB 封顶，
/// 其余条目仍严格受主预算约束；过期表面切换时立即清零）。
pub(crate) const PROTECTED_THUMB_MAX: usize = 64;
/// 布局未就绪哨兵（与 set_space / Query 写入的初始签名一致）。
const LAYOUT_UNSET: (u8, usize, usize, u32, bool) = (255, 0, 0, 0, false);

/// 把一帧登记的可见缩略图路径整理为有界保留区：
/// 按首次出现的可见顺序（从最靠前/左上的可见项开始）去重，满额后放弃靠后的条目，
/// 绝不像 `pop_front` 那样把最靠前的可见项挤掉。
pub(crate) fn bounded_protected_thumb_paths<I>(paths: I, max: usize) -> VecDeque<PathBuf>
where
    I: IntoIterator<Item = PathBuf>,
{
    let mut out = VecDeque::new();
    if max == 0 {
        return out;
    }
    for path in paths {
        if out.iter().any(|existing| existing == &path) {
            continue;
        }
        if out.len() >= max {
            break;
        }
        out.push_back(path);
    }
    out
}

/// 清空保护区三件套状态；返回是否原本存在需要同步给图片缓存的保留项。
pub(crate) fn clear_protection_state(
    protected: &mut VecDeque<PathBuf>,
    frame_paths: &mut Vec<PathBuf>,
    dirty: &mut bool,
) -> bool {
    let had_protection = !protected.is_empty() || *dirty;
    protected.clear();
    frame_paths.clear();
    *dirty = false;
    had_protection
}

/// 给定行高列表、视口顶部偏移与视口高度，返回与视口矩形相交的行下标范围。
/// 与 GPUI 虚拟列表按像素相交的可见口径一致，供保护区按当前偏移精确生成。
pub(crate) fn visible_row_range(heights: &[f32], scroll_top: f32, viewport_h: f32) -> Range<usize> {
    if heights.is_empty() || !scroll_top.is_finite() || !viewport_h.is_finite() || viewport_h <= 0.0 {
        return heights.len()..heights.len();
    }
    let top = scroll_top.max(0.0);
    let bottom = top + viewport_h;
    let mut y = 0.0f32;
    let mut start: Option<usize> = None;
    let mut end = 0usize;
    for (ix, raw_h) in heights.iter().enumerate() {
        let h = if raw_h.is_finite() { (*raw_h).max(0.0) } else { 0.0 };
        let row_top = y;
        let row_bottom = y + h;
        if row_bottom > top && row_top < bottom {
            if start.is_none() {
                start = Some(ix);
            }
            end = ix + 1;
        }
        y = row_bottom;
        if start.is_some() && y >= bottom {
            break;
        }
    }
    match start {
        Some(s) => s..end,
        None => heights.len()..heights.len(),
    }
}

impl AppView {
    pub fn thumb_for(&mut self, id: &str, px: u32) -> Option<PathBuf> {
        // 官网 iframe 已滚出视口：离屏休眠期间不再发起新解码，回屏后按可见卡片补载。
        #[cfg(target_family = "wasm")]
        if !self.web_demo_visible {
            return None;
        }
        let cached = self.library.thumbs.get(id, px);
        if cached.is_some() {
            return cached;
        }
        // 已有落在盘上的缩略图索引：直接拼出缓存路径并 is_file 命中，不等后台回包。
        if let Some(path) = self.resolve_hint_thumb(id, px) {
            return Some(path);
        }
        let key = (id.to_string(), px);
        if self.library.thumbs.pending.contains(&key)
            || self.library.thumbs.failed.contains(&key)
        {
            return None;
        }
        // 网页版每帧最多发起 3 张新缩略图（360px）：快滚跨过几十张时，其余卡片
        // 本帧保留骨架，渲染结束处会再要一帧继续按可见顺序加载；命中缓存零延迟。
        // 桌面端配额为 usize::MAX，行为与旧版完全一致。
        if !self.library.thumbs.gate.admit(false, THUMB_LOADS_PER_FRAME) {
            return None;
        }
        self.library.thumbs.pending.insert(key);
        self.bg.send(Job::Thumb {
            id: id.to_string(),
            px,
            generation: self.library.thumbs.generation(),
        });
        None
    }

    fn resolve_hint_thumb(&mut self, id: &str, px: u32) -> Option<PathBuf> {
        #[cfg(target_family = "wasm")]
        {
            let _ = (id, px);
            None
        }
        #[cfg(not(target_family = "wasm"))]
        {
            let lib = self.lib.as_ref()?;
            let root = lib.root.clone();
            let library_id = lib.id.clone();
            let thumbs_dir = crate::state::thumb_cache::thumbs_cache_dir(&root);
            let path = crate::state::thumb_cache::resolve_thumb_hint(
                &thumbs_dir,
                &root,
                &library_id,
                id,
                px,
            )?;
            self.library.thumbs.insert(id.to_string(), px, path.clone());
            Some(path)
        }
    }

    /// 记住本帧 Quiet / Apple 网格卡片渲染过的缩略图路径。
    pub(crate) fn note_quiet_thumb_path(&mut self, path: &std::path::Path) {
        if !self.quiet_gallery_active() {
            return;
        }
        self.library.gallery_frame_paths.push(path.to_path_buf());
    }

    fn visible_viewport_height(&self, measured: f32) -> f32 {
        if measured.is_finite() && measured > 0.0 {
            measured
        } else {
            self.viewport_h
        }
    }

    fn collection_visible_thumb_paths(&self) -> Option<Vec<PathBuf>> {
        if self.collection.rows.is_empty() || self.collection.items.is_empty() {
            return None;
        }
        let measured = self.collection.list_handle.bounds().size.height.as_f32();
        let viewport = self.visible_viewport_height(measured);
        if !(viewport > 0.0) {
            return None;
        }
        let offset_y = self.collection.list_handle.offset().y.as_f32();
        let scroll_top = if offset_y.is_finite() { (-offset_y).max(0.0) } else { 0.0 };
        let heights: Vec<f32> = self
            .collection
            .rows
            .iter()
            .map(|row| row.height.as_f32())
            .collect();
        let range = visible_row_range(&heights, scroll_top, viewport);
        let mut out = Vec::new();
        if self.space == AppSpace::Clips {
            let last = self.collection.rows.len().saturating_sub(1);
            for row_ix in range {
                if row_ix == 0 || row_ix >= last {
                    continue;
                }
                let Some(item) = self.collection.items.get(row_ix - 1) else {
                    continue;
                };
                if item.has_cover
                    && let Some(path) = self.library.thumbs.peek(&item.id, 512)
                {
                    out.push(path);
                }
            }
            return Some(out);
        }
        match self.navigation.view_mode {
            ViewMode::List => {
                let last = self.collection.rows.len().saturating_sub(1);
                for row_ix in range {
                    if row_ix == 0 || row_ix >= last {
                        continue;
                    }
                    if let Some(item) = self.collection.items.get(row_ix - 1)
                        && let Some(path) = self.library.thumbs.peek(&item.id, 512)
                    {
                        out.push(path);
                    }
                }
            }
            ViewMode::Rows => {
                let cols = self.collection.cols.max(1);
                let last = self.collection.rows.len().saturating_sub(1);
                for row_ix in range {
                    if row_ix == 0 || row_ix >= last {
                        continue;
                    }
                    let start = (row_ix - 1).saturating_mul(cols);
                    let end = (start + cols).min(self.collection.items.len());
                    for item in &self.collection.items[start..end] {
                        if let Some(path) = self.library.thumbs.peek(&item.id, 512) {
                            out.push(path);
                        }
                    }
                }
            }
            ViewMode::Waterfall => {
                let top = scroll_top.max(0.0);
                let bottom = top + viewport;
                let mut visible: Vec<&CardPos> = self
                    .collection
                    .mason
                    .iter()
                    .filter(|card| card.y < bottom && card.y + card.h > top)
                    .collect();
                visible.sort_by(|a, b| {
                    a.y.partial_cmp(&b.y)
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal))
                        .then_with(|| a.ix.cmp(&b.ix))
                });
                for card in visible {
                    if let Some(item) = self.collection.items.get(card.ix)
                        && let Some(path) = self.library.thumbs.peek(&item.id, 512)
                    {
                        out.push(path);
                    }
                }
            }
        }
        Some(out)
    }

    fn quiet_visible_thumb_path(&self, flat_ix: usize, px: u32) -> Option<PathBuf> {
        let image = self.quiet.flat.get(flat_ix)?;
        let root = self
            .quiet
            .item_root(flat_ix)
            .or_else(|| self.quiet.root.clone())?;
        let source = image.thumb_source(&root);
        if let Some(path) = self.quiet.thumbs.peek(&(source, px)) {
            return Some(path);
        }
        if !image.is_apple_photo() && image.ext() == "svg" {
            return Some(image.abs_path(&root));
        }
        None
    }

    fn quiet_visible_thumb_paths(&self) -> Option<Vec<PathBuf>> {
        if self.quiet.flat.is_empty() {
            return Some(Vec::new());
        }
        let mut out = Vec::new();
        if self.is_apple_repo_active() {
            let layout = self.quiet.apple.timeline.layout()?;
            let scroll_top = self.apple_timeline_scroll_top();
            let measured = self
                .quiet
                .apple
                .timeline_scroll
                .bounds()
                .size
                .height
                .as_f32();
            let viewport = self.visible_viewport_height(measured);
            if !(viewport > 0.0) {
                return None;
            }
            for hit in layout.visible_hits(scroll_top, viewport) {
                if let Some(path) = self.quiet_visible_thumb_path(hit.flat_ix, hit.px) {
                    out.push(path);
                }
            }
            return Some(out);
        }
        let mode = self.quiet.layout_key.0;
        let measured = self.quiet.scroll.bounds().size.height.as_f32();
        let viewport = self.visible_viewport_height(measured);
        if !(viewport > 0.0) {
            return None;
        }
        let offset_y = self.quiet.scroll.offset().y.as_f32();
        let scroll_top = if offset_y.is_finite() { (-offset_y).max(0.0) } else { 0.0 };
        if mode == 0 {
            if self.quiet.sizes.is_empty() {
                return None;
            }
            let top = scroll_top.max(0.0);
            let bottom = top + viewport;
            let mut visible: Vec<&ui::quiet_gallery_view::QuietCardPos> = self
                .quiet
                .masonry
                .iter()
                .filter(|card| card.y < bottom && card.y + card.h > top)
                .collect();
            visible.sort_by(|a, b| {
                a.y.partial_cmp(&b.y)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal))
                    .then_with(|| a.ix.cmp(&b.ix))
            });
            for card in visible {
                if let Some(path) = self.quiet_visible_thumb_path(card.ix, 512) {
                    out.push(path);
                }
            }
            return Some(out);
        }
        if self.quiet.sizes.is_empty() {
            return None;
        }
        let heights: Vec<f32> = self
            .quiet
            .sizes
            .iter()
            .map(|size| size.height.as_f32())
            .collect();
        let range = visible_row_range(&heights, scroll_top, viewport);
        let cols = if mode >= 2 { 1 } else { self.quiet.layout_key.1.max(1) };
        let px = if mode >= 2 { 256 } else { 512 };
        for row_ix in range {
            let Some(row) = self.quiet.rows.get(row_ix) else {
                continue;
            };
            if row.start == usize::MAX {
                continue;
            }
            let end = (row.start + cols).min(self.quiet.flat.len());
            for flat_ix in row.start..end {
                if let Some(path) = self.quiet_visible_thumb_path(flat_ix, px) {
                    out.push(path);
                }
            }
        }
        Some(out)
    }

    /// 按当前视口真实可见行计算本表面的缩略图保留集合（不依赖上一帧渲染残留）。
    fn visible_surface_thumb_paths(&self) -> Option<Vec<PathBuf>> {
        if self.collection.layout_sig == LAYOUT_UNSET {
            return None;
        }
        if self.space == AppSpace::Gallery && self.quiet_gallery_active() {
            return self.quiet_visible_thumb_paths();
        }
        if self.space == AppSpace::Gallery || self.space == AppSpace::Clips {
            return self.collection_visible_thumb_paths();
        }
        Some(Vec::new())
    }

    /// 当前表面可见缩略图路径的预测兜底（仅用于布局尚未上报真实渲染范围时）。
    pub(crate) fn collection_visible_paths_fallback(&self) -> Vec<PathBuf> {
        self.visible_surface_thumb_paths().unwrap_or_default()
    }

    /// 按虚拟列表最终 `visible_range` 与真实偏移收集当前实际绘制的首屏缩略图路径。
    /// 几何计算走 `state::image_surface::rendered_range_indices`（瀑布流去重+视口裁剪）。
    pub(crate) fn collection_rendered_thumb_paths(
        &mut self,
        range: std::ops::Range<usize>,
    ) -> Vec<PathBuf> {
        if self.collection.items.is_empty() || range.is_empty() {
            return Vec::new();
        }
        let total_rows = self.collection.rows.len();
        let is_waterfall = self.space != AppSpace::Clips
            && matches!(self.navigation.view_mode, ViewMode::Waterfall);
        let (scroll_top, viewport) = if is_waterfall {
            let measured = self.collection.list_handle.bounds().size.height.as_f32();
            let viewport = self.visible_viewport_height(measured);
            let offset_y = self.collection.list_handle.offset().y.as_f32();
            let scroll_top = if offset_y.is_finite() {
                (-offset_y).max(0.0)
            } else {
                0.0
            };
            (scroll_top, viewport)
        } else {
            (0.0, 0.0)
        };
        let indices = crate::state::image_surface::rendered_range_indices(
            self.space,
            self.navigation.view_mode,
            range,
            total_rows,
            self.collection.items.len(),
            self.collection.cols.max(1),
            |ix| self.collection.items.get(ix).is_some_and(|item| item.has_cover),
            &self.collection.mason_bands,
            scroll_top,
            viewport,
        );
        let visible_items: Vec<ItemSummary> = indices
            .into_iter()
            .filter_map(|ix| self.collection.items.get(ix).cloned())
            .collect();
        let mut paths: Vec<PathBuf> = Vec::new();
        for item in visible_items {
            let path = if item.origin.is_some() {
                self.external_thumb_for(&item, 512)
            } else {
                self.thumb_for(&item.id, 512)
            };
            let Some(path) = path else {
                continue;
            };
            if paths.iter().any(|existing| existing == &path) {
                continue;
            }
            paths.push(path);
            if paths.len() >= PROTECTED_THUMB_MAX {
                break;
            }
        }
        paths
    }

    /// 真实 prepaint 可见区间登记：由 `VisibleRangeProbe` 在元素 prepaint 阶段调用，
    /// measure_item 合成调用不会触发；登记与 tiers 提交走同一生产函数。
    pub(crate) fn record_prepaint_visible_range(
        &mut self,
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) {
        let paths = self.collection_rendered_thumb_paths(range.clone());
        let generation = self.library.library_generation;
        let record = crate::state::image_surface::VisibleRangeRecord {
            space: self.space,
            library_generation: generation,
            query_key: self.collection.applied_query_key.clone(),
            range,
            paths,
            main_gallery: self.space == AppSpace::Gallery && !self.quiet_gallery_active(),
            active_max: PROTECTED_THUMB_MAX,
        };
        let cache = self.library.image_cache.clone();
        let surface = &mut self.library.image_surface;
        let mut recorded = false;
        cache.update(cx, |cache, _| {
            recorded = crate::state::image_surface::record_visible_range(
                surface,
                cache,
                crate::state::image_surface::VisibleRangePhase::Prepaint,
                record,
            );
        });
        if recorded {
            let tiers = self.library.image_surface.protection_tiers(generation);
            self.library.gallery_protected_paths = tiers.active_paths.into_iter().collect();
            self.library.gallery_protection_dirty = false;
        }
    }

    /// 把当前表面视口可见缩略图同步为图片缓存保留区。
    /// 布局尚未就绪时退回本帧渲染登记（同样按可见顺序去重保留最前面的条目）。
    pub(crate) fn sync_gallery_protected_images(&mut self, cx: &mut Context<Self>) {
        let frame_paths = std::mem::take(&mut self.library.gallery_frame_paths);
        // 列表真为空是显式清理路径：清空活动保护但保留回访保留集；record 空结果本身保守忽略。
        let collection_empty = !self.quiet_gallery_active()
            && matches!(self.space, AppSpace::Gallery | AppSpace::Clips)
            && (self.collection.items.is_empty() || self.collection.rows.is_empty());
        if collection_empty && !self.library.image_surface.active_paths().is_empty() {
            self.library.image_surface.clear_active();
            self.library.gallery_protection_dirty = true;
        }
        let next = match self.visible_surface_thumb_paths() {
            Some(paths) => bounded_protected_thumb_paths(paths, PROTECTED_THUMB_MAX),
            None => bounded_protected_thumb_paths(frame_paths, PROTECTED_THUMB_MAX),
        };
        if self.space == AppSpace::Gallery && self.quiet_gallery_active() {
            let generation = self.library.library_generation;
            let query_key = self.collection.applied_query_key.clone();
            let quiet_paths: Vec<PathBuf> = next.iter().cloned().collect();
            self.library.image_surface.set_predicted_active(
                self.space,
                generation,
                &query_key,
                quiet_paths,
                PROTECTED_THUMB_MAX,
            );
        }
        if next != self.library.gallery_protected_paths {
            self.library.gallery_protected_paths = next;
            self.library.gallery_protection_dirty = true;
        }
        if !self.library.gallery_protection_dirty {
            return;
        }
        self.library.gallery_protection_dirty = false;
        let paths: Vec<PathBuf> = self.library.gallery_protected_paths.iter().cloned().collect();
        let revisit = self
            .library
            .image_surface
            .gallery_revisit_paths(self.library.library_generation);
        let cache = self.library.image_cache.clone();
        cache.update(cx, |cache, _| cache.apply_protection_tiers(paths, revisit));
    }

    /// 表面切换（空间 / 导航 / QuietRepo / 打开覆盖层）：立刻清空旧表面活动保留区，
    /// 保留 Gallery 回访保留集（其清理只走换库 / 失效 / 冷缩 / 覆盖）。
    pub(crate) fn clear_protected_thumb_paths(&mut self, cx: &mut Context<Self>) {
        let had_surface_active = !self.library.image_surface.active_paths().is_empty();
        let had_protection = clear_protection_state(
            &mut self.library.gallery_protected_paths,
            &mut self.library.gallery_frame_paths,
            &mut self.library.gallery_protection_dirty,
        );
        self.library.image_surface.clear_active();
        if had_protection || had_surface_active {
            let cache = self.library.image_cache.clone();
            cache.update(cx, |cache, _| cache.set_protected_paths(Vec::new()));
        }
    }

    /// 条目失效（重抓/换封面/视频下载/删除）：同时清内存路径与磁盘上全部尺寸（含 128px）索引，
    /// 并把旧路径从缓存保护/回访键中统一回收。
    pub(crate) fn evict_item_thumbnails(&mut self, id: &str, cx: &mut Context<Self>) {
        let removed_paths = self.library.thumbs.paths_for_item(id);
        self.library.thumbs.evict_item(id);
        #[cfg(not(target_family = "wasm"))]
        if let Some(lib) = &self.lib {
            let thumbs_dir = crate::state::thumb_cache::thumbs_cache_dir(&lib.root);
            crate::state::thumb_cache::remove_thumb_hints(&thumbs_dir, id);
        }
        self.presentation.thumb_displayed_path.remove(id);
        self.presentation.thumb_fade.remove(id);
        if removed_paths.is_empty() {
            return;
        }
        let generation = self.library.library_generation;
        let cache = self.library.image_cache.clone();
        let surface = &mut self.library.image_surface;
        cache.update(cx, |cache, _| {
            crate::state::image_surface::invalidate_surface_paths(
                surface,
                cache,
                generation,
                &removed_paths,
            );
        });
        self.library.gallery_protected_paths = self
            .library
            .image_surface
            .active_paths()
            .iter()
            .cloned()
            .collect();
        self.library
            .gallery_frame_paths
            .retain(|path| !removed_paths.iter().any(|dead| dead == path));
        self.library.gallery_protection_dirty = false;
    }

    fn gallery_thumbs_dir(&self) -> Option<PathBuf> {
        self.lib
            .as_ref()
            .map(|lib| crate::state::thumb_cache::thumbs_cache_dir(&lib.root))
    }

    /// 该路径是否可能被 Gallery 网格共享（当前受保护路径、回访保留路径或缓存里的 512 网格缩略图）。
    pub(crate) fn is_gallery_shared_thumb_path(&self, path: &std::path::Path) -> bool {
        if self
            .library
            .gallery_protected_paths
            .iter()
            .any(|item| item == path)
            || self
                .library
                .image_surface
                .active_paths()
                .iter()
                .any(|item| item == path)
            || self
                .library
                .image_surface
                .gallery_revisit()
                .is_some_and(|reserve| reserve.paths.iter().any(|item| item == path))
        {
            return true;
        }
        let Some(thumbs_dir) = self.gallery_thumbs_dir() else {
            return false;
        };
        crate::state::thumb_cache::is_gallery_grid_thumb_path(path, &thumbs_dir)
    }

    /// 新空间首帧 rows 重建完成后，把延迟的旧空间图片释放真正入队；
    /// 仍被 Gallery 网格共享/保护的路径永不强制释放，交给缓存 LRU 自然回收。
    pub(crate) fn flush_deferred_image_releases(&mut self) {
        if self.library.deferred_image_releases.is_empty()
            || self.collection.layout_sig == LAYOUT_UNSET
        {
            return;
        }
        let paths = std::mem::take(&mut self.library.deferred_image_releases);
        let thumbs_dir = self.gallery_thumbs_dir();
        let kept = crate::state::thumb_cache::filter_gallery_shared_release_paths(
            paths,
            &self.library.gallery_protected_paths,
            thumbs_dir.as_deref(),
        );
        self.library.pending_image_releases.extend(kept);
    }
}

#[cfg(test)]
#[path = "../../tests/unit/thumb_protection_tests.rs"]
mod tests;
