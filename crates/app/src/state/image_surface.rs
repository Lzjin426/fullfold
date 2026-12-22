//! 当前可见表面首屏路径与主图库回访保留集状态机（纯逻辑，便于回归测试）。
//!
//! - 活动可见集：当前空间真实渲染登记的首屏缩略图路径（有界去重、按可见顺序）；
//! - Gallery 回访保留集：离开主图库时冻结的最后真实首屏，带库代际 + 查询键；
//! - 两者一同提交给主池做分层保护，换库 / 失效 / 冷缩 / 查询键变化时回收过期键。

use std::ops::Range;
use std::path::PathBuf;

use crate::AppSpace;
use crate::image_cache::{BudgetedImageCache, GALLERY_REVISIT_MAX_ENTRIES};
use crate::{CardPos, ViewMode};

/// 虚拟列表渲染回调阶段：`MeasureProbe` 是 gpui-base `measure_item` 合成的测量调用
/// （默认 `0..1`），绝不代表真实首屏；只有 `Prepaint` 可见区间允许登记保护/首屏。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VisibleRangePhase {
    MeasureProbe,
    Prepaint,
}

/// 一次真实可见区间渲染登记的输入快照。
#[derive(Clone)]
pub(crate) struct VisibleRangeRecord {
    pub(crate) space: AppSpace,
    pub(crate) library_generation: u64,
    pub(crate) query_key: String,
    pub(crate) range: Range<usize>,
    pub(crate) paths: Vec<PathBuf>,
    pub(crate) main_gallery: bool,
    pub(crate) active_max: usize,
}

/// 按虚拟列表最终可见区间计算实际绘制的条目下标（瀑布流按 owner_band 去重并做视口裁剪）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn rendered_range_indices(
    space: AppSpace,
    view_mode: ViewMode,
    range: Range<usize>,
    total_rows: usize,
    item_count: usize,
    cols: usize,
    has_cover: impl Fn(usize) -> bool,
    mason_bands: &[Vec<CardPos>],
    scroll_top: f32,
    scroll_viewport: f32,
) -> Vec<usize> {
    if item_count == 0 || range.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    if space == AppSpace::Clips {
        for row_ix in range {
            if row_ix == 0 || row_ix + 1 >= total_rows {
                continue;
            }
            let ix = row_ix - 1;
            if ix < item_count && has_cover(ix) {
                out.push(ix);
            }
        }
        return out;
    }
    match view_mode {
        ViewMode::List => {
            for row_ix in range {
                if row_ix == 0 || row_ix + 1 >= total_rows {
                    continue;
                }
                let ix = row_ix - 1;
                if ix < item_count {
                    out.push(ix);
                }
            }
        }
        ViewMode::Rows => {
            let cols = cols.max(1);
            for row_ix in range {
                if row_ix == 0 || row_ix + 1 >= total_rows {
                    continue;
                }
                let start = (row_ix - 1).saturating_mul(cols);
                let end = (start + cols).min(item_count);
                if start < end {
                    out.extend(start..end);
                }
            }
        }
        ViewMode::Waterfall => {
            if !scroll_viewport.is_finite() || scroll_viewport <= 0.0 {
                return Vec::new();
            }
            let scroll_top = if scroll_top.is_finite() {
                scroll_top.max(0.0)
            } else {
                0.0
            };
            let bottom = scroll_top + scroll_viewport;
            let first_visible_band = range.start;
            let mut cards: Vec<CardPos> = Vec::new();
            for row_ix in range {
                let Some(bucket) = mason_bands.get(row_ix) else {
                    continue;
                };
                for card in bucket {
                    if crate::masonry::owner_band(card.y, card.h, first_visible_band)
                        != Some(row_ix)
                    {
                        continue;
                    }
                    if card.ix < item_count
                        && card.y < bottom
                        && card.y + card.h > scroll_top
                        && !cards.iter().any(|existing| existing.ix == card.ix)
                    {
                        cards.push(*card);
                    }
                }
            }
            cards.sort_by(|a, b| {
                a.y.partial_cmp(&b.y)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| {
                        a.x.partial_cmp(&b.x)
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .then_with(|| a.ix.cmp(&b.ix))
            });
            out.extend(cards.into_iter().map(|card| card.ix));
        }
    }
    out
}

/// 真实 prepaint 可见区间登记入口：measure 合成调用、空区间、空路径一律保守忽略，
/// 绝不覆盖非空 active/last_gallery/revisit 快照；登记成功后同步两层保护到主池。
pub(crate) fn record_visible_range(
    surface: &mut ImageSurfaceState,
    cache: &mut BudgetedImageCache,
    phase: VisibleRangePhase,
    record: VisibleRangeRecord,
) -> bool {
    if phase != VisibleRangePhase::Prepaint
        || record.range.is_empty()
        || record.paths.is_empty()
    {
        return false;
    }
    surface.record_rendered(
        record.space,
        record.library_generation,
        &record.query_key,
        record.paths,
        record.main_gallery,
        record.active_max,
    );
    let tiers = surface.protection_tiers(record.library_generation);
    cache.apply_protection_tiers(tiers.active_paths, tiers.revisit_paths);
    true
}

/// 源文件版本/路径失效的统一入口：同步清活动集/回访集与主池保护键并重提 tiers。
pub(crate) fn invalidate_surface_paths(
    surface: &mut ImageSurfaceState,
    cache: &mut BudgetedImageCache,
    library_generation: u64,
    paths: &[PathBuf],
) {
    if paths.is_empty() {
        return;
    }
    surface.invalidate_paths(paths);
    cache.forget_protection_paths(paths);
    let tiers = surface.protection_tiers(library_generation);
    cache.apply_protection_tiers(tiers.active_paths, tiers.revisit_paths);
}

/// 表面归属：库代际 + 查询键，快速 A→B→A 只认当前代际与当前查询视图。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SurfaceOwner {
    pub(crate) library_generation: u64,
    pub(crate) query_key: String,
}

/// 冻结的 Gallery 回访保留集（有界首屏路径 + 归属）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GalleryRevisitReserve {
    pub(crate) owner: SurfaceOwner,
    pub(crate) paths: Vec<PathBuf>,
}

/// 一次表面状态变化后提交给主池的两层保护路径。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SpaceImageTransition {
    pub(crate) active_paths: Vec<PathBuf>,
    pub(crate) revisit_paths: Vec<PathBuf>,
}

/// 按可见顺序去重并截断到上限。
pub(crate) fn bounded_unique_paths<I>(paths: I, max: usize) -> Vec<PathBuf>
where
    I: IntoIterator<Item = PathBuf>,
{
    let mut out = Vec::new();
    if max == 0 {
        return out;
    }
    for path in paths {
        if out.iter().any(|existing| existing == &path) {
            continue;
        }
        out.push(path);
        if out.len() >= max {
            break;
        }
    }
    out
}

#[derive(Default)]
pub(crate) struct ImageSurfaceState {
    active_paths: Vec<PathBuf>,
    active_owner: Option<SurfaceOwner>,
    last_gallery_paths: Vec<PathBuf>,
    last_gallery_owner: Option<SurfaceOwner>,
    gallery_revisit: Option<GalleryRevisitReserve>,
}

impl ImageSurfaceState {
    /// 切空间：离开 Gallery 时冻结最后真实首屏；进入 Gallery 时先按当前代际与查询键校验回访集。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn on_space_switch(
        &mut self,
        from: AppSpace,
        to: AppSpace,
        library_generation: u64,
        leaving_gallery_key: &str,
        entering_query_key: &str,
        fallback_gallery_paths: Vec<PathBuf>,
        active_max: usize,
        entering_list_restored: bool,
    ) -> SpaceImageTransition {
        if from == AppSpace::Gallery && to != AppSpace::Gallery {
            let key = if leaving_gallery_key.is_empty() {
                self.last_gallery_owner
                    .as_ref()
                    .map(|owner| owner.query_key.clone())
                    .unwrap_or_default()
            } else {
                leaving_gallery_key.to_string()
            };
            let last_matches = self.last_gallery_owner.as_ref().is_some_and(|owner| {
                owner.library_generation == library_generation
                    && (key.is_empty() || owner.query_key == key)
            });
            let paths = if last_matches && !self.last_gallery_paths.is_empty() {
                self.last_gallery_paths.clone()
            } else {
                fallback_gallery_paths
            };
            let paths = bounded_unique_paths(paths, GALLERY_REVISIT_MAX_ENTRIES);
            self.gallery_revisit = (!paths.is_empty()).then(|| GalleryRevisitReserve {
                owner: SurfaceOwner {
                    library_generation,
                    query_key: key,
                },
                paths,
            });
        }
        if self
            .gallery_revisit
            .as_ref()
            .is_some_and(|reserve| reserve.owner.library_generation != library_generation)
        {
            self.gallery_revisit = None;
        }
        match to {
            AppSpace::Gallery => {
                let valid = entering_list_restored
                    && self
                        .gallery_revisit
                        .as_ref()
                        .is_some_and(|reserve| reserve.owner.query_key == entering_query_key);
                if !valid {
                    self.gallery_revisit = None;
                }
                self.active_paths = self
                    .gallery_revisit
                    .as_ref()
                    .map(|reserve| reserve.paths.clone())
                    .unwrap_or_default();
                let initial = self.active_paths.clone();
                self.active_paths = bounded_unique_paths(initial, active_max);
                self.active_owner = Some(SurfaceOwner {
                    library_generation,
                    query_key: entering_query_key.to_string(),
                });
            }
            AppSpace::Clips => {
                self.active_paths.clear();
                self.active_owner = Some(SurfaceOwner {
                    library_generation,
                    query_key: entering_query_key.to_string(),
                });
            }
        }
        SpaceImageTransition {
            active_paths: self.active_paths.clone(),
            revisit_paths: self.gallery_revisit_paths(library_generation),
        }
    }

    /// 登记当前表面真实渲染出的首屏路径（`main_gallery` 仅主图库网格为真，Quiet/外部库不覆盖主图库快照）。
    pub(crate) fn record_rendered(
        &mut self,
        space: AppSpace,
        library_generation: u64,
        query_key: &str,
        paths: Vec<PathBuf>,
        main_gallery: bool,
        active_max: usize,
    ) {
        // 空记录（合成测量/尚未解析出路径）保守忽略，绝不覆盖非空保护快照；
        // 列表真为空的清理由切空间/清库/显式空表面清理路径负责。
        if paths.is_empty() {
            return;
        }
        let active = bounded_unique_paths(paths, active_max);
        self.active_paths = active.clone();
        self.active_owner = Some(SurfaceOwner {
            library_generation,
            query_key: query_key.to_string(),
        });
        if space == AppSpace::Gallery && main_gallery {
            if self.gallery_revisit.as_ref().is_some_and(|reserve| {
                reserve.owner.library_generation != library_generation
                    || (!query_key.is_empty() && reserve.owner.query_key != query_key)
            }) {
                self.gallery_revisit = None;
            }
            self.last_gallery_paths = active;
            self.last_gallery_owner = Some(SurfaceOwner {
                library_generation,
                query_key: query_key.to_string(),
            });
        }
    }

    /// 仅登记当前活动面（静默图库 / 预测兜底），不刷新主图库最后真实首屏快照。
    pub(crate) fn set_predicted_active(
        &mut self,
        space: AppSpace,
        library_generation: u64,
        query_key: &str,
        paths: Vec<PathBuf>,
        active_max: usize,
    ) {
        self.active_paths = bounded_unique_paths(paths, active_max);
        self.active_owner = Some(SurfaceOwner {
            library_generation,
            query_key: format!("pred:{}:{query_key}", space.as_str()),
        });
    }

    pub(crate) fn gallery_revisit_paths(&self, library_generation: u64) -> Vec<PathBuf> {
        self.gallery_revisit
            .as_ref()
            .filter(|reserve| reserve.owner.library_generation == library_generation)
            .map(|reserve| reserve.paths.clone())
            .unwrap_or_default()
    }

    pub(crate) fn protection_tiers(&self, library_generation: u64) -> SpaceImageTransition {
        SpaceImageTransition {
            active_paths: self.active_paths.clone(),
            revisit_paths: self.gallery_revisit_paths(library_generation),
        }
    }

    pub(crate) fn active_paths(&self) -> &[PathBuf] {
        &self.active_paths
    }

    pub(crate) fn gallery_revisit(&self) -> Option<&GalleryRevisitReserve> {
        self.gallery_revisit.as_ref()
    }

    /// 源文件版本 / 路径失效：同步从活动集、最后首屏与回访集移除。
    pub(crate) fn invalidate_paths(&mut self, paths: &[PathBuf]) {
        let removed = |path: &PathBuf| paths.iter().any(|dead| dead == path);
        self.active_paths.retain(|path| !removed(path));
        self.last_gallery_paths.retain(|path| !removed(path));
        if let Some(reserve) = &mut self.gallery_revisit {
            reserve.paths.retain(|path| !removed(path));
            if reserve.paths.is_empty() {
                self.gallery_revisit = None;
            }
        }
    }

    /// 后台冷缩后只保留仍驻留缓存的回访路径，过期键统一回收。
    pub(crate) fn retain_gallery_revisit_only(&mut self, keep: &[PathBuf]) {
        if let Some(reserve) = &mut self.gallery_revisit {
            reserve
                .paths
                .retain(|path| keep.iter().any(|kept| kept == path));
            if reserve.paths.is_empty() {
                self.gallery_revisit = None;
            }
        }
    }

    pub(crate) fn clear_active(&mut self) {
        self.active_paths.clear();
        self.active_owner = None;
    }

    pub(crate) fn clear_for_library(&mut self) {
        *self = Self::default();
    }

    #[cfg(test)]
    pub(crate) fn last_gallery_path_count(&self) -> usize {
        self.last_gallery_paths.len()
    }

}
