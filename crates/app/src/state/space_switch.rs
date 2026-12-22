//! 空间切换的图像保护/滚动隔离唯一生产入口：`AppView::set_space` 与回归测试共用。

use std::path::PathBuf;

use crate::AppSpace;
use crate::image_cache::BudgetedImageCache;
use crate::state::collection::CollectionState;
use crate::state::image_surface::{ImageSurfaceState, SpaceImageTransition};

/// 一次切空间所需的纯状态输入。
pub(crate) struct SpaceSwitchRequest {
    pub(crate) from: AppSpace,
    pub(crate) to: AppSpace,
    pub(crate) library_generation: u64,
    pub(crate) leaving_gallery_key: String,
    pub(crate) entering_query_key: String,
    pub(crate) fallback_gallery_paths: Vec<PathBuf>,
    pub(crate) active_max: usize,
    pub(crate) from_scroll_key: String,
    pub(crate) to_scroll_key: String,
}

/// 切空间完成后的状态结果。
pub(crate) struct SpaceSwitchResult {
    pub(crate) transition: SpaceImageTransition,
    pub(crate) entering_list_restored: bool,
}

/// 完整执行一次空间切换的集合/图像/缓存状态机：
/// 1) 记住旧空间滚动偏移与列表快照；2) 换全新滚动句柄隔离 deferred scroll；
/// 3) 清旧活动保护（回访保留集保留）；4) 同步恢复新空间列表；
/// 5) 校验代际/查询键并冻结/恢复 Gallery 回访保留集；6) 提交两层保护 tier；
/// 7) 为新空间准备首帧滚动恢复（使用新句柄）。
pub(crate) fn apply_space_switch_state(
    surface: &mut ImageSurfaceState,
    collection: &mut CollectionState,
    cache: &mut BudgetedImageCache,
    request: SpaceSwitchRequest,
) -> SpaceSwitchResult {
    let y = -collection.list_handle.offset().y.as_f32();
    if y.is_finite() && y >= 0.0 {
        collection
            .scroll_memory
            .insert((request.from, request.from_scroll_key.clone()), y);
    }
    collection.remember_space_list(request.from);
    collection.replace_scroll_handle_for_space(request.to);
    surface.clear_active();
    let restored = collection.restore_space_list(request.to, &request.entering_query_key);
    let transition = surface.on_space_switch(
        request.from,
        request.to,
        request.library_generation,
        &request.leaving_gallery_key,
        &request.entering_query_key,
        request.fallback_gallery_paths,
        request.active_max,
        restored,
    );
    cache.apply_protection_tiers(
        transition.active_paths.clone(),
        transition.revisit_paths.clone(),
    );
    collection.pending_scroll_restore = Some(
        collection
            .scroll_memory
            .get(&(request.to, request.to_scroll_key))
            .copied()
            .unwrap_or(0.0),
    );
    collection.scroll_restore_query_gen = None;
    collection.reset_scroll_pending = true;
    SpaceSwitchResult {
        transition,
        entering_list_restored: restored,
    }
}
