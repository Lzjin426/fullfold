//! v0.1.8 剪藏切回图像闪烁拔根修复回归（挂载于 `image_cache.rs`）。
//!
//! 测试直接驱动 `AppView::set_space` 使用的同一空间切换状态机、真实缓存/列表几何与
//! 预览/卡片生产决策函数；不读真实图库或配置，不手工写保护键。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{RenderImage, Resource, ScrollStrategy, point, px};

use crate::state::collection::CollectionState;
use crate::state::image_surface::{
    ImageSurfaceState, VisibleRangePhase, VisibleRangeRecord, invalidate_surface_paths,
    record_visible_range, rendered_range_indices,
};
use crate::state::presentation::{QuietCardFadeTracker, quiet_card_fade_plan};
use crate::state::space_switch::{SpaceSwitchRequest, apply_space_switch_state};
use crate::state::thumb_cache::ThumbCache;
use crate::ui::thumb_layers::thumb_layer_plan;
use crate::{AppSpace, CardPos, ViewMode};

const MB: usize = 1024 * 1024;
const ACTIVE_MAX: usize = 64;

fn ready_image() -> Arc<RenderImage> {
    let buffer = image::RgbaImage::from_pixel(4, 4, image::Rgba([32, 96, 160, 255]));
    Arc::new(RenderImage::new(vec![image::Frame::new(buffer)]))
}

impl super::BudgetedImageCache {
    fn v018_insert_ready(&mut self, path: &str, bytes: usize, image: Arc<RenderImage>) -> Resource {
        let resource = Resource::from(PathBuf::from(path));
        self.entries.insert(
            resource.clone(),
            super::Entry {
                item: None,
                bytes,
                test_decoded_bytes: Some(bytes),
                test_ready_image: Some(image),
                test_failed: false,
            },
        );
        self.bytes = self.bytes.saturating_add(bytes);
        if self.is_oversize_entry(&resource) {
            self.pin(&resource);
        } else {
            self.touch(&resource);
        }
        let _ = self.take_evictions();
        resource
    }

    fn v018_insert_pending(&mut self, path: &str) -> Resource {
        let resource = Resource::from(PathBuf::from(path));
        self.entries.insert(
            resource.clone(),
            super::Entry {
                item: None,
                bytes: 0,
                test_decoded_bytes: None,
                test_ready_image: None,
                test_failed: false,
            },
        );
        self.pending_bytes.push(resource.clone());
        self.touch(&resource);
        resource
    }

    fn v018_complete_ready(&mut self, path: &str, bytes: usize, image: Arc<RenderImage>) {
        let resource = Resource::from(PathBuf::from(path));
        if let Some(entry) = self.entries.get_mut(&resource) {
            entry.test_ready_image = Some(image);
            entry.test_decoded_bytes = Some(bytes);
        }
        let _ = self.reconcile_pending();
    }

    fn v018_insert_failed(&mut self, path: &str) -> Resource {
        let resource = Resource::from(PathBuf::from(path));
        self.entries.insert(
            resource.clone(),
            super::Entry {
                item: None,
                bytes: 0,
                test_decoded_bytes: None,
                test_ready_image: None,
                test_failed: true,
            },
        );
        self.touch(&resource);
        resource
    }

    fn v018_bytes(&self) -> usize {
        self.bytes
    }

    fn v018_entries_len(&self) -> usize {
        self.entries.len()
    }

    fn v018_revisit_contains(&self, path: &Path) -> bool {
        self.revisit_protected
            .contains(&Resource::from(path.to_path_buf()))
    }

    fn v018_protected_contains(&self, path: &Path) -> bool {
        self.protected
            .contains(&Resource::from(path.to_path_buf()))
    }

    fn v018_revisit_count(&self) -> usize {
        self.revisit_protected.len()
    }

    fn v018_cold_evict(&mut self) -> usize {
        self.take_cold_evictions().len()
    }

    fn v018_drain_for_clear(&mut self) {
        let _ = self.drain_for_clear();
    }
}

fn gallery_path(i: usize) -> PathBuf {
    PathBuf::from(format!("/lib/cache/thumbs/gallery-{i}-512.jpg"))
}

fn clip_path(i: usize) -> PathBuf {
    PathBuf::from(format!("/lib/cache/thumbs/clip-{i}-512.jpg"))
}

fn record(
    cache: &mut super::BudgetedImageCache,
    surface: &mut ImageSurfaceState,
    phase: VisibleRangePhase,
    space: AppSpace,
    generation: u64,
    query_key: &str,
    range: std::ops::Range<usize>,
    paths: Vec<PathBuf>,
    main_gallery: bool,
) -> bool {
    record_visible_range(
        surface,
        cache,
        phase,
        VisibleRangeRecord {
            space,
            library_generation: generation,
            query_key: query_key.to_string(),
            range,
            paths,
            main_gallery,
            active_max: ACTIVE_MAX,
        },
    )
}

fn switch(
    cache: &mut super::BudgetedImageCache,
    surface: &mut ImageSurfaceState,
    collection: &mut CollectionState,
    from: AppSpace,
    to: AppSpace,
    generation: u64,
    leaving_gallery_key: &str,
    entering_query_key: &str,
) -> crate::state::space_switch::SpaceSwitchResult {
    apply_space_switch_state(
        surface,
        collection,
        cache,
        SpaceSwitchRequest {
            from,
            to,
            library_generation: generation,
            leaving_gallery_key: leaving_gallery_key.to_string(),
            entering_query_key: entering_query_key.to_string(),
            fallback_gallery_paths: Vec::new(),
            active_max: ACTIVE_MAX,
            from_scroll_key: "all".to_string(),
            to_scroll_key: "all".to_string(),
        },
    )
}

/// 考卷 1：驱动真实切空间状态机入口 Gallery → Clips → Gallery（40 条 512 首屏）。
#[test]
fn exam1_gallery_revisit_survives_clips_eviction_and_restores_first_frame_ready() {
    let budget = super::IMAGE_BUDGET_BYTES;
    let cap = super::IMAGE_ENTRY_CAP;
    let mut cache = super::BudgetedImageCache::with_limits(budget, cap);
    let mut surface = ImageSurfaceState::default();
    let mut collection = CollectionState::empty_for_test();
    let library_generation = 1u64;
    let gallery: Vec<PathBuf> = (0..40).map(gallery_path).collect();

    // Gallery 首屏真实 prepaint 登记（40 条）→ 解码完成 → 暖填充到预算临界。
    assert!(record(
        &mut cache,
        &mut surface,
        VisibleRangePhase::Prepaint,
        AppSpace::Gallery,
        library_generation,
        "gallery-key",
        0..gallery.len(),
        gallery.clone(),
        true,
    ));
    let mut gallery_arcs = Vec::new();
    for path in &gallery {
        let arc = ready_image();
        cache.v018_insert_ready(path.to_str().expect("utf8"), MB, arc.clone());
        gallery_arcs.push(arc);
    }
    let filler_count = budget / MB - gallery.len();
    for i in 0..filler_count {
        cache.v018_insert_ready(
            &format!("/lib/cache/thumbs/filler-{i}-512.jpg"),
            MB,
            ready_image(),
        );
    }
    assert!(cache.v018_bytes() <= budget, "热身阶段总字节不得超预算");
    assert!(cache.v018_entries_len() <= cap, "热身阶段条目数不得超上限");

    collection.applied_query_key = "gallery-key".to_string();
    collection.list_handle.set_offset(point(px(0.), px(-240.)));
    collection.list_handle.scroll_to_item(3, ScrollStrategy::Top);
    let old_gallery_handle = collection.list_handle.clone();

    // 真实状态机：Gallery → Clips，冻结 40 条 Gallery 首屏回访保留集。
    let left = switch(
        &mut cache,
        &mut surface,
        &mut collection,
        AppSpace::Gallery,
        AppSpace::Clips,
        library_generation,
        "gallery-key",
        "clips-key",
    );
    assert_eq!(
        left.transition.revisit_paths, gallery,
        "离开 Gallery 必须冻结最后真实首屏"
    );
    assert!(left.transition.active_paths.is_empty());
    assert_eq!(old_gallery_handle.offset().y.as_f32(), -240.0);
    assert_eq!(collection.list_handle.offset().y.as_f32(), 0.0);
    assert!(!std::ptr::eq(
        old_gallery_handle.base_handle(),
        collection.list_handle.base_handle()
    ));
    for path in &gallery {
        assert!(cache.v018_revisit_contains(path), "切到 Clips 后回访首屏键必须保留");
    }

    // Clips 连续滚动加载 64 张不同 512 封面，触发主池 LRU 压力；回访首屏零淘汰。
    for i in 0..64usize {
        let start = i.saturating_sub(7);
        let visible: Vec<PathBuf> = (start..=i).map(clip_path).collect();
        assert!(record(
            &mut cache,
            &mut surface,
            VisibleRangePhase::Prepaint,
            AppSpace::Clips,
            library_generation,
            "clips-key",
            1..(1 + visible.len()),
            visible,
            false,
        ));
        cache.v018_insert_ready(clip_path(i).to_str().expect("utf8"), MB, ready_image());
        assert!(cache.v018_bytes() <= budget, "Clips 压测期间总字节必须严守预算");
        assert!(cache.v018_entries_len() <= cap, "Clips 压测期间条目数必须严守上限");
        for path in &gallery {
            assert!(
                cache.v018_revisit_contains(path),
                "Clips 第 {i} 张封面不得把 Gallery 回访首屏挤出保护集"
            );
        }
    }
    for (path, expected) in gallery.iter().zip(&gallery_arcs) {
        let readied = cache
            .ready_image(path)
            .expect("Gallery 回访首屏条目必须仍在缓存且位图就绪");
        assert!(Arc::ptr_eq(&readied, expected), "回访首屏必须复用原就绪句柄");
    }

    // Clips 自身偏移不得污染 Gallery 首帧；切回 Gallery 首帧 100% 位图就绪命中。
    collection.list_handle.set_offset(point(px(0.), px(-640.)));
    let old_clips_handle = collection.list_handle.clone();
    let back = switch(
        &mut cache,
        &mut surface,
        &mut collection,
        AppSpace::Clips,
        AppSpace::Gallery,
        library_generation,
        "",
        "gallery-key",
    );
    assert!(back.entering_list_restored, "切回 Gallery 必须命中空间列表快照");
    assert_eq!(
        back.transition.revisit_paths, gallery,
        "切回 Gallery 仍识别当前代际回访保留"
    );
    assert_eq!(
        back.transition.active_paths, gallery,
        "切回 Gallery 首帧先保护回访首屏"
    );
    assert_eq!(old_clips_handle.offset().y.as_f32(), -640.0);
    assert_eq!(collection.list_handle.offset().y.as_f32(), 0.0);
    assert!(!std::ptr::eq(
        old_clips_handle.base_handle(),
        collection.list_handle.base_handle()
    ));
    collection.apply_layout_rebuild_scroll_offset();
    assert_eq!(
        collection.list_handle.offset().y.as_f32(),
        -240.0,
        "首帧恢复偏移精确落到新句柄，不被 Clips 偏移或旧 deferred scroll 篡改"
    );
    for (path, expected) in gallery.iter().zip(&gallery_arcs) {
        let plan = cache.thumb_presentation(Some(path), None);
        assert!(plan.current_ready, "切回首帧必须位图就绪：{}", path.display());
        assert!(!plan.show_backdrop, "位图就绪当帧不得再显示占位底色");
        assert!(
            plan.current_image
                .as_ref()
                .is_some_and(|image| Arc::ptr_eq(image, expected)),
            "切回首帧必须直接复用原 Arc<RenderImage>"
        );
    }

    // 源文件版本 / 路径失效：统一清理过期保护键。
    let dead = gallery[3].clone();
    invalidate_surface_paths(
        &mut surface,
        &mut cache,
        library_generation,
        std::slice::from_ref(&dead),
    );
    assert!(
        !surface
            .gallery_revisit()
            .is_some_and(|reserve| reserve.paths.contains(&dead)),
        "失效路径必须从回访保留集移除"
    );
    assert!(!cache.v018_revisit_contains(&dead), "失效路径必须清理缓存回访键");
    assert!(!cache.v018_protected_contains(&dead));
    assert!(cache.v018_bytes() <= budget);
    assert!(cache.v018_entries_len() <= cap);

    // 后台冷缩：回访键随被逐出条目回收，总字节/条目数仍严守上限。
    let removed = cache.v018_cold_evict();
    assert!(removed > 0, "后台冷缩必须真实回收冷条目");
    assert!(cache.v018_bytes() <= super::COLD_SHRINK_BUDGET_BYTES);
    let kept_revisit = cache.revisit_paths_present();
    surface.retain_gallery_revisit_only(&kept_revisit);
    assert!(
        gallery.iter().any(|path| cache.ready_image(path).is_none()),
        "冷缩必须回收至少一张 Gallery 回访首屏"
    );
    for path in &gallery {
        if cache.ready_image(path).is_none() {
            assert!(
                !cache.v018_revisit_contains(path),
                "被冷缩逐出的回访条目必须清理回访键"
            );
            assert!(
                !surface
                    .gallery_revisit()
                    .is_some_and(|reserve| reserve.paths.contains(path)),
                "后台冷缩必须同步清理回访状态过期键"
            );
        }
    }
    assert!(cache.v018_entries_len() <= super::COLD_SHRINK_ENTRY_CAP);

    // 换库 / 快速 A→B→A：只认当前库代际，旧回访键整体回收。
    let mut gen_surface = ImageSurfaceState::default();
    let mut gen_cache = super::BudgetedImageCache::with_limits(8 * MB, 64);
    let gen_path = gallery_path(0);
    assert!(record(
        &mut gen_cache,
        &mut gen_surface,
        VisibleRangePhase::Prepaint,
        AppSpace::Gallery,
        11,
        "g",
        0..1,
        vec![gen_path.clone()],
        true,
    ));
    gen_cache.v018_insert_ready(gen_path.to_str().expect("utf8"), MB, ready_image());
    let mut gen_collection = CollectionState::empty_for_test();
    gen_collection.applied_query_key = "g".to_string();
    switch(
        &mut gen_cache,
        &mut gen_surface,
        &mut gen_collection,
        AppSpace::Gallery,
        AppSpace::Clips,
        11,
        "g",
        "c",
    );
    assert!(gen_surface.gallery_revisit().is_some());
    assert_eq!(gen_cache.v018_revisit_count(), 1);
    let stale = switch(
        &mut gen_cache,
        &mut gen_surface,
        &mut gen_collection,
        AppSpace::Clips,
        AppSpace::Gallery,
        12,
        "",
        "g",
    );
    assert!(
        stale.transition.revisit_paths.is_empty(),
        "旧库代际回访键不得被新代际识别"
    );
    assert!(stale.transition.active_paths.is_empty());
    assert_eq!(gen_cache.v018_revisit_count(), 0, "换库不得残留旧回访键");
    gen_cache.v018_drain_for_clear();
    gen_surface.clear_for_library();
    assert!(gen_surface.gallery_revisit().is_none());
    assert_eq!(gen_cache.v018_entries_len(), 0);
}

/// 考卷 1 附：切空间滚动句柄隔离（由生产状态机入口实际执行）。
#[test]
fn exam1_scroll_handle_is_isolated_across_space_switch() {
    let mut collection = CollectionState::empty_for_test();
    collection.applied_query_key = "g".to_string();
    collection.list_handle.set_offset(point(px(0.), px(-480.)));
    collection.list_handle.scroll_to_item(5, ScrollStrategy::Top);
    let old_handle = collection.list_handle.clone();
    let mut surface = ImageSurfaceState::default();
    let mut cache = super::BudgetedImageCache::with_limits(8 * MB, 64);
    assert!(record(
        &mut cache,
        &mut surface,
        VisibleRangePhase::Prepaint,
        AppSpace::Gallery,
        1,
        "g",
        0..1,
        vec![gallery_path(0)],
        true,
    ));
    switch(
        &mut cache,
        &mut surface,
        &mut collection,
        AppSpace::Gallery,
        AppSpace::Clips,
        1,
        "g",
        "c",
    );
    assert_eq!(old_handle.offset().y.as_f32(), -480.0, "旧句柄偏移不受影响");
    assert_eq!(
        collection.list_handle.offset().y.as_f32(),
        0.0,
        "新空间从全新句柄开始"
    );
    assert!(!std::ptr::eq(
        old_handle.base_handle(),
        collection.list_handle.base_handle()
    ));
    collection.list_handle.set_offset(point(px(0.), px(-640.)));
    switch(
        &mut cache,
        &mut surface,
        &mut collection,
        AppSpace::Clips,
        AppSpace::Gallery,
        1,
        "",
        "g",
    );
    collection.apply_layout_rebuild_scroll_offset();
    assert_eq!(
        collection.list_handle.offset().y.as_f32(),
        -480.0,
        "首帧恢复偏移精确落到新句柄"
    );
}

/// 考卷 1 附：回访配额至少覆盖 40 条真实 512 条目（1 MiB/条），且预算/条目上限与配额严格回收。
#[test]
fn exam1b_revisit_quota_covers_40_hot_512_and_enforces_caps() {
    assert!(super::GALLERY_REVISIT_MAX_ENTRIES >= 40);
    assert!(super::GALLERY_REVISIT_MAX_BYTES >= 40 * MB);
    assert!(super::GALLERY_REVISIT_MAX_BYTES <= super::IMAGE_BUDGET_BYTES);
    let budget = super::IMAGE_BUDGET_BYTES;

    // 40 条首屏在配额内、总预算内零淘汰。
    let mut cache = super::BudgetedImageCache::with_limits(budget, super::IMAGE_ENTRY_CAP);
    let mut surface = ImageSurfaceState::default();
    let gallery: Vec<PathBuf> = (0..40).map(gallery_path).collect();
    assert!(record(
        &mut cache,
        &mut surface,
        VisibleRangePhase::Prepaint,
        AppSpace::Gallery,
        1,
        "g",
        0..gallery.len(),
        gallery.clone(),
        true,
    ));
    for path in &gallery {
        cache.v018_insert_ready(path.to_str().expect("utf8"), MB, ready_image());
    }
    let mut collection = CollectionState::empty_for_test();
    collection.applied_query_key = "g".to_string();
    switch(
        &mut cache,
        &mut surface,
        &mut collection,
        AppSpace::Gallery,
        AppSpace::Clips,
        1,
        "g",
        "c",
    );
    for path in &gallery {
        assert!(cache.v018_revisit_contains(path), "40 条回访首屏必须在配额内零淘汰");
        assert!(cache.ready_image(path).is_some());
    }

    // 总预算优先保活动可见：40 条活动封面 + 40 条回访超过 72 MiB 时先淘汰回访、不淘汰活动。
    let clips: Vec<PathBuf> = (0..40).map(clip_path).collect();
    assert!(record(
        &mut cache,
        &mut surface,
        VisibleRangePhase::Prepaint,
        AppSpace::Clips,
        1,
        "c",
        1..41,
        clips.clone(),
        false,
    ));
    let mut clip_arcs = Vec::new();
    for path in &clips {
        let arc = ready_image();
        cache.v018_insert_ready(path.to_str().expect("utf8"), MB, arc.clone());
        clip_arcs.push(arc);
    }
    assert!(cache.v018_bytes() <= budget);
    assert_eq!(cache.v018_bytes(), budget, "超预算后总字节约回 72 MiB");
    assert!(cache.v018_revisit_count() <= 32, "总预算压力必须先淘汰回访保留集");
    assert!(!cache.v018_revisit_contains(&gallery[0]), "最旧回访条目应被总预算淘汰");
    for (path, arc) in clips.iter().zip(&clip_arcs) {
        let ready = cache.ready_image(path).expect("活动可见条目不得被预算淘汰");
        assert!(Arc::ptr_eq(&ready, arc));
    }

    // 条目 cap 压力：活动优先，回访从最旧开始回收，最终条目数严守上限。
    let mut cap_cache = super::BudgetedImageCache::with_limits(1024 * MB, 48);
    let mut cap_surface = ImageSurfaceState::default();
    let cap_gallery: Vec<PathBuf> = (0..48).map(gallery_path).collect();
    assert!(record(
        &mut cap_cache,
        &mut cap_surface,
        VisibleRangePhase::Prepaint,
        AppSpace::Gallery,
        2,
        "g",
        0..cap_gallery.len(),
        cap_gallery.clone(),
        true,
    ));
    for path in &cap_gallery {
        cap_cache.v018_insert_ready(path.to_str().expect("utf8"), 1024, ready_image());
    }
    let mut cap_collection = CollectionState::empty_for_test();
    cap_collection.applied_query_key = "g".to_string();
    switch(
        &mut cap_cache,
        &mut cap_surface,
        &mut cap_collection,
        AppSpace::Gallery,
        AppSpace::Clips,
        2,
        "g",
        "c",
    );
    assert_eq!(cap_cache.v018_revisit_count(), 48);
    let cap_clips: Vec<PathBuf> = (0..12).map(clip_path).collect();
    assert!(record(
        &mut cap_cache,
        &mut cap_surface,
        VisibleRangePhase::Prepaint,
        AppSpace::Clips,
        2,
        "c",
        1..13,
        cap_clips.clone(),
        false,
    ));
    for path in &cap_clips {
        cap_cache.v018_insert_ready(path.to_str().expect("utf8"), 1024, ready_image());
    }
    assert!(cap_cache.v018_entries_len() <= 48, "条目上限必须严守");
    assert!(cap_cache.v018_revisit_count() <= 36, "条目 cap 压力应先回收最旧回访项");
    assert!(!cap_cache.v018_revisit_contains(&cap_gallery[0]));
    for path in &cap_clips {
        assert!(cap_cache.ready_image(path).is_some(), "活动可见条目必须保留");
    }

    // 字节配额（2 MiB/条）必须压到 48 MiB 以内；超量路径本身按条数上限截断。
    let mut byte_cache = super::BudgetedImageCache::with_limits(256 * MB, 360);
    let many: Vec<PathBuf> = (0..60)
        .map(|i| PathBuf::from(format!("/lib/cache/thumbs/many-{i}-512.jpg")))
        .collect();
    byte_cache.set_revisit_protected_paths(many);
    assert_eq!(
        byte_cache.v018_revisit_count(),
        super::GALLERY_REVISIT_MAX_ENTRIES,
        "回访键条数必须截断到上限"
    );
    let byte_paths: Vec<PathBuf> = (0..40)
        .map(|i| PathBuf::from(format!("/lib/cache/thumbs/byte-{i}-512.jpg")))
        .collect();
    byte_cache.set_revisit_protected_paths(byte_paths.clone());
    for path in &byte_paths {
        byte_cache.v018_insert_ready(path.to_str().expect("utf8"), 2 * MB, ready_image());
    }
    assert!(
        byte_cache.v018_revisit_count() <= 24,
        "48 MiB 字节配额下 2 MiB/条最多保留 24 条"
    );
    assert!(byte_cache.v018_bytes() <= 256 * MB);
}

/// 考卷 2：真实 ThumbCache 路径命中 + 主池 Pending/Missing/Ready/Failed 渲染计划决策。
#[test]
fn exam2_path_hit_bitmap_miss_keeps_backdrop_until_bitmap_ready() {
    let id = "cap_exam2";
    let path = PathBuf::from("/lib/cache/thumbs/cap_exam2-new-512.jpg");
    let old_path = PathBuf::from("/lib/cache/thumbs/cap_exam2-old-512.jpg");

    let mut thumbs = ThumbCache::default();
    thumbs.insert(id.to_string(), 512, path.clone());
    // 真实 ThumbCache 路径命中，但主池位图仍是解码中。
    let hit_path = thumbs.peek(id, 512).expect("ThumbCache 路径命中");
    let mut cache = super::BudgetedImageCache::with_limits(8 * MB, 64);
    cache.v018_insert_pending(path.to_str().expect("utf8"));
    let pending_plan = thumb_layer_plan(Some(&hit_path), &cache, None);
    assert!(pending_plan.show_backdrop, "有路径但位图冷必须保留占位底色");
    assert!(!pending_plan.reveal_ready, "位图未就绪不得跳过揭示淡入");
    assert!(!pending_plan.presentation.current_ready);
    assert!(pending_plan.presentation.current_image.is_none());

    // 同图旧路径仍有可画位图时继续画旧图，等新位图就绪后原子替换。
    let old_arc = ready_image();
    cache.v018_insert_ready(old_path.to_str().expect("utf8"), 256 * 1024, old_arc.clone());
    let pending_with_old = thumb_layer_plan(Some(&hit_path), &cache, Some(&old_path));
    assert!(pending_with_old.show_backdrop, "旧图过渡期间仍保留底色");
    assert!(!pending_with_old.presentation.current_ready);
    assert!(pending_with_old.reveal_ready, "旧图可画时可直接继续绘制旧图");
    assert!(
        pending_with_old
            .presentation
            .fallback_image
            .as_ref()
            .is_some_and(|image| Arc::ptr_eq(image, &old_arc)),
        "有同图旧可画位图必须继续绘制旧图"
    );

    // 异步解码完成：当帧即撤底色、直接满亮出图且不再淡入。
    let new_arc = ready_image();
    cache.v018_complete_ready(path.to_str().expect("utf8"), 512 * 1024, new_arc.clone());
    let ready_plan = thumb_layer_plan(Some(&hit_path), &cache, Some(&old_path));
    assert!(!ready_plan.show_backdrop, "位图就绪当帧必须撤回占位底色");
    assert!(ready_plan.reveal_ready, "位图就绪当帧直接揭示，不再多余淡入");
    assert!(ready_plan.presentation.current_ready);
    assert!(
        ready_plan
            .presentation
            .current_image
            .as_ref()
            .is_some_and(|image| Arc::ptr_eq(image, &new_arc)),
        "就绪当帧使用新位图原子替换旧图"
    );
    assert!(ready_plan.presentation.fallback_image.is_none());

    // 路径存在但主池 Missing：仍保持占位，不按 thumb.is_some() 误判就绪。
    let empty_cache = super::BudgetedImageCache::with_limits(8 * MB, 64);
    let missing_plan = thumb_layer_plan(Some(&hit_path), &empty_cache, None);
    assert!(missing_plan.show_backdrop, "位图缺失必须保留占位底色");
    assert!(!missing_plan.reveal_ready);

    // 加载失败：稳定持久占位，不露出空洞也不误判就绪。
    let bad = PathBuf::from("/lib/cache/thumbs/bad-512.jpg");
    cache.v018_insert_failed(bad.to_str().expect("utf8"));
    let failed_plan = thumb_layer_plan(Some(&bad), &cache, None);
    assert!(failed_plan.show_backdrop, "加载失败必须转稳定持久占位");
    assert!(!failed_plan.reveal_ready);
    assert!(!failed_plan.presentation.current_ready);
    assert!(failed_plan.presentation.current_image.is_none());
}

/// 考卷 3：预览底垫/动图/透明格式 + Quiet 复挂淡入生产决策矩阵。
#[test]
fn exam3_preview_borrows_main_pool_hot_thumb_and_quiet_remount_skips_fade() {
    let thumb = PathBuf::from("/lib/cache/thumbs/cap_exam3-512.jpg");
    let jpg = PathBuf::from("/lib/files/orig.jpg");
    let png = PathBuf::from("/lib/files/orig.png");
    let webp = PathBuf::from("/lib/files/orig.webp");
    let mut main_cache = super::BudgetedImageCache::with_limits(
        super::IMAGE_BUDGET_BYTES,
        super::IMAGE_ENTRY_CAP,
    );
    let arc = ready_image();
    main_cache.v018_insert_ready(thumb.to_str().expect("utf8"), MB, arc.clone());
    let reader_empty = super::BudgetedImageCache::with_limits(
        super::READER_IMAGE_BUDGET_BYTES,
        super::READER_IMAGE_ENTRY_CAP,
    );

    // 不透明 JPEG：空 reader 池时也不加载，只读主池热图并直接返回同一 Arc 句柄。
    match crate::preview_card_underlay_plan(
        &jpg,
        Some(&thumb),
        false,
        &reader_empty,
        &main_cache,
    ) {
        crate::PreviewUnderlayPlan::MainPool(image) => {
            assert!(Arc::ptr_eq(&image, &arc), "预览底垫必须直接复用主池就绪 512 Arc");
        }
        crate::PreviewUnderlayPlan::None => panic!("主池热图必须能直接作为不透明 JPEG 底垫"),
    }
    assert_eq!(reader_empty.v018_entries_len(), 0, "不得在 reader 池冷加载底垫或主图");
    assert_eq!(main_cache.v018_entries_len(), 1, "只读查询不得触发额外加载");

    // 真主图就绪（reader 池有主图）→ 原子撤底垫。
    let mut reader_ready = super::BudgetedImageCache::with_limits(
        super::READER_IMAGE_BUDGET_BYTES,
        super::READER_IMAGE_ENTRY_CAP,
    );
    reader_ready.v018_insert_ready(jpg.to_str().expect("utf8"), MB, ready_image());
    assert!(matches!(
        crate::preview_card_underlay_plan(
            &jpg,
            Some(&thumb),
            false,
            &reader_ready,
            &main_cache
        ),
        crate::PreviewUnderlayPlan::None
    ));

    // 透明 PNG/WebP 静态图：即使传入底垫也绝不挂底垫。
    for transparent in [&png, &webp] {
        match crate::ready_preview_state(
            transparent.clone(),
            Some(thumb.clone()),
            false,
            &main_cache,
        ) {
            crate::PreviewAssetState::Ready { underlay, .. } => {
                assert!(
                    underlay.is_none(),
                    "透明格式不得保留底垫：{}",
                    transparent.display()
                );
            }
            other => panic!("应返回 Ready：{other:?}"),
        }
        assert!(matches!(
            crate::preview_card_underlay_plan(
                transparent,
                Some(&thumb),
                false,
                &reader_empty,
                &main_cache
            ),
            crate::PreviewUnderlayPlan::None
        ));
    }
    match crate::ready_preview_state(jpg.clone(), Some(thumb.clone()), false, &main_cache) {
        crate::PreviewAssetState::Ready { underlay, .. } => {
            assert_eq!(underlay, Some(thumb.clone()), "不透明 JPEG 主池热图应携带底垫");
        }
        other => panic!("应返回 Ready：{other:?}"),
    }
    let cold_main_cache = super::BudgetedImageCache::with_limits(8 * MB, 64);
    assert!(matches!(
        crate::preview_card_underlay_plan(
            &jpg,
            Some(&thumb),
            false,
            &reader_empty,
            &cold_main_cache
        ),
        crate::PreviewUnderlayPlan::None
    ));

    // 可解码动图 GIF/APNG/WebP：真实探针走 animated 主图路径，绝不挂常驻 512 underlay。
    let dir = tempfile::tempdir().expect("tempdir");
    let gif = dir.path().join("anim.gif");
    let apng = dir.path().join("anim.apng");
    let animated_webp = dir.path().join("anim.webp");
    std::fs::write(&gif, b"GIF89a\x01\x00\x01\x00\x00\x00\x00;").unwrap();
    std::fs::write(&apng, b"\x89PNG\r\n\x1a\n").unwrap();
    let mut webp_bytes = b"RIFF\x1a\x00\x00\x00WEBPVP8X\x0a\x00\x00\x00\x02".to_vec();
    webp_bytes.extend_from_slice(&[0u8; 9]);
    std::fs::write(&animated_webp, &webp_bytes).unwrap();
    for animated in [&gif, &apng, &animated_webp] {
        assert!(
            crate::animated_images::is_decodable_animated_path(animated),
            "应嗅探为可解码动图：{}",
            animated.display()
        );
        match crate::ready_preview_state(
            animated.clone(),
            Some(thumb.clone()),
            true,
            &main_cache,
        ) {
            crate::PreviewAssetState::Ready { underlay, .. } => {
                assert!(underlay.is_none(), "动图主图不得挂常驻 underlay");
            }
            other => panic!("动图 Ready 应无底垫：{other:?}"),
        }
        assert!(matches!(
            crate::preview_card_underlay_plan(
                animated,
                Some(&thumb),
                true,
                &reader_empty,
                &main_cache
            ),
            crate::PreviewUnderlayPlan::None
        ));
        crate::animated_images::invalidate_animated_probe(animated);
    }
    drop(dir);

    // Quiet/外部库：同一业务键 + 路径版本首次可画播放一次 160ms 淡入；热图复挂直接满 alpha。
    let mut quiet_cache = super::BudgetedImageCache::with_limits(8 * MB, 64);
    let path_v1 = PathBuf::from("/quiet/thumbs/alice-1-512.jpg");
    let path_v2 = PathBuf::from("/quiet/thumbs/alice-2-512.jpg");
    let cold_thumb = PathBuf::from("/quiet/thumbs/cold-512.jpg");
    let arc_v1 = ready_image();
    let arc_v2 = ready_image();
    quiet_cache.v018_insert_ready(path_v1.to_str().expect("utf8"), MB, arc_v1.clone());
    quiet_cache.v018_insert_ready(path_v2.to_str().expect("utf8"), MB, arc_v2.clone());
    quiet_cache.v018_insert_pending(cold_thumb.to_str().expect("utf8"));
    let mut tracker = QuietCardFadeTracker::default();
    let t0 = web_time::Instant::now();
    let cold = quiet_card_fade_plan(&mut tracker, "qg:alice", Some(&cold_thumb), &quiet_cache, t0);
    assert!(cold.ready_image.is_none());
    assert!(!cold.animate_fade, "位图未就绪不得播放淡入");
    let first = quiet_card_fade_plan(&mut tracker, "qg:alice", Some(&path_v1), &quiet_cache, t0);
    assert!(
        first.ready_image.as_ref().is_some_and(|image| Arc::ptr_eq(image, &arc_v1)),
        "Quiet 卡片直接复用主池就绪 Arc"
    );
    assert!(first.animate_fade, "首次可画必须播放淡入");
    let during = quiet_card_fade_plan(
        &mut tracker,
        "qg:alice",
        Some(&path_v1),
        &quiet_cache,
        t0 + Duration::from_millis(40),
    );
    assert!(during.animate_fade, "淡入未完成期间必须保持同一动画元素");
    let done = quiet_card_fade_plan(
        &mut tracker,
        "qg:alice",
        Some(&path_v1),
        &quiet_cache,
        t0 + Duration::from_millis(200),
    );
    assert!(!done.animate_fade, "160ms 淡入完成后结束动画");
    let remount = quiet_card_fade_plan(
        &mut tracker,
        "qg:alice",
        Some(&path_v1),
        &quiet_cache,
        t0 + Duration::from_millis(500),
    );
    assert!(!remount.animate_fade, "已展示过的同键+路径热图复挂必须直接满 alpha");
    assert!(remount.ready_image.as_ref().is_some_and(|image| Arc::ptr_eq(image, &arc_v1)));
    let new_version = quiet_card_fade_plan(
        &mut tracker,
        "qg:alice",
        Some(&path_v2),
        &quiet_cache,
        t0 + Duration::from_millis(500),
    );
    assert!(new_version.animate_fade, "路径版本变化视为首次可画并重播淡入");
    assert!(new_version.ready_image.as_ref().is_some_and(|image| Arc::ptr_eq(image, &arc_v2)));
    let new_key = quiet_card_fade_plan(
        &mut tracker,
        "qg:bob",
        Some(&path_v1),
        &quiet_cache,
        t0 + Duration::from_millis(500),
    );
    assert!(new_key.animate_fade, "新业务键首次可画仍播放淡入");
    tracker.clear();
    let after_clear = quiet_card_fade_plan(
        &mut tracker,
        "qg:alice",
        Some(&path_v1),
        &quiet_cache,
        t0 + Duration::from_millis(600),
    );
    assert!(after_clear.animate_fade, "换库/清空后重新首播");
}

/// 阻断 1：measure_item 合成 0..1 调用绝不能污染活动保护/最后首屏/回访快照。
#[test]
fn repair_measure_probe_never_pollutes_surface_or_protection() {
    let budget = 8 * MB;
    let mut cache = super::BudgetedImageCache::with_limits(budget, 64);
    let mut surface = ImageSurfaceState::default();
    let generation = 1u64;
    let gallery: Vec<PathBuf> = (0..3).map(gallery_path).collect();
    let arcs: Vec<Arc<RenderImage>> = (0..3).map(|_| ready_image()).collect();
    assert!(record(
        &mut cache,
        &mut surface,
        VisibleRangePhase::Prepaint,
        AppSpace::Gallery,
        generation,
        "gallery-key",
        1..2,
        gallery.clone(),
        true,
    ));
    for (path, arc) in gallery.iter().zip(&arcs) {
        cache.v018_insert_ready(path.to_str().expect("utf8"), MB, arc.clone());
    }
    let active_before = surface.active_paths().to_vec();
    let last_before = surface.last_gallery_path_count();
    assert_eq!(active_before, gallery);
    assert_eq!(last_before, 3);

    // 模拟 measure_item 合成 0..1 调用（子集/空）：任何空间/模式都必须完全忽略。
    for (space, paths, main_gallery) in [
        (AppSpace::Gallery, vec![gallery[0].clone()], true),
        (AppSpace::Gallery, Vec::new(), true),
        (AppSpace::Gallery, vec![gallery[1].clone()], false),
        (AppSpace::Clips, vec![clip_path(0)], false),
    ] {
        assert!(!record(
            &mut cache,
            &mut surface,
            VisibleRangePhase::MeasureProbe,
            space,
            generation,
            "gallery-key",
            0..1,
            paths,
            main_gallery,
        ));
        assert_eq!(surface.active_paths(), active_before.as_slice());
        assert_eq!(surface.last_gallery_path_count(), last_before);
        assert!(surface.gallery_revisit().is_none());
        for path in &gallery {
            assert!(cache.v018_protected_contains(path));
        }
    }
    // 空记录本身保守忽略，不能清非空保护。
    surface.record_rendered(
        AppSpace::Gallery,
        generation,
        "gallery-key",
        Vec::new(),
        true,
        ACTIVE_MAX,
    );
    assert_eq!(surface.active_paths(), active_before.as_slice());
    assert_eq!(surface.last_gallery_path_count(), last_before);

    // 模拟 measure 布局阶段加载 band0 新图：保护未清空，活动可见条目不得被挤出。
    for i in 0..(budget / MB - 3) {
        cache.v018_insert_ready(
            &format!("/lib/cache/thumbs/fill-{i}-512.jpg"),
            MB,
            ready_image(),
        );
    }
    let band0 = gallery_path(99);
    assert!(!record(
        &mut cache,
        &mut surface,
        VisibleRangePhase::MeasureProbe,
        AppSpace::Gallery,
        generation,
        "gallery-key",
        0..1,
        vec![band0.clone()],
        true,
    ));
    cache.v018_insert_ready(band0.to_str().expect("utf8"), MB, ready_image());
    assert!(cache.v018_bytes() <= budget);
    for (path, arc) in gallery.iter().zip(&arcs) {
        let readied = cache.ready_image(path).expect("活动条目不得被 measure 加载挤出");
        assert!(Arc::ptr_eq(&readied, arc));
    }

    // 切到 Clips 后已有回访集，再模拟 Clips measure 0..1：回访/首屏不得变化。
    let mut collection = CollectionState::empty_for_test();
    collection.applied_query_key = "gallery-key".to_string();
    let left = switch(
        &mut cache,
        &mut surface,
        &mut collection,
        AppSpace::Gallery,
        AppSpace::Clips,
        generation,
        "gallery-key",
        "clips-key",
    );
    assert_eq!(left.transition.revisit_paths, gallery);
    let revisit_before = surface.gallery_revisit().cloned();
    assert!(!record(
        &mut cache,
        &mut surface,
        VisibleRangePhase::MeasureProbe,
        AppSpace::Clips,
        generation,
        "clips-key",
        0..1,
        vec![clip_path(0)],
        false,
    ));
    assert!(surface.active_paths().is_empty());
    assert_eq!(surface.gallery_revisit(), revisit_before.as_ref());
    for path in &gallery {
        assert!(cache.v018_revisit_contains(path));
        assert!(cache.ready_image(path).is_some());
    }
}

/// 阻断 1：真实 range 的几何（Waterfall 可见带/裁剪去重、Rows/List/Clips、单项与末行 len1）。
#[test]
fn repair_real_visible_ranges_waterfall_rows_list_clips_and_single_item() {
    let mut cache = super::BudgetedImageCache::with_limits(8 * MB, 64);
    let mut surface = ImageSurfaceState::default();
    let gallery: Vec<PathBuf> = (0..10).map(gallery_path).collect();

    let bands: Vec<Vec<CardPos>> = vec![
        vec![
            CardPos { ix: 0, x: 0.0, y: 0.0, h: 100.0 },
            CardPos { ix: 1, x: 0.0, y: 700.0, h: 250.0 },
        ],
        vec![
            CardPos { ix: 1, x: 0.0, y: 700.0, h: 250.0 },
            CardPos { ix: 2, x: 0.0, y: 820.0, h: 150.0 },
            CardPos { ix: 3, x: 0.0, y: 780.0, h: 50.0 },
        ],
    ];
    let waterfall = rendered_range_indices(
        AppSpace::Gallery,
        ViewMode::Waterfall,
        1..2,
        bands.len(),
        10,
        2,
        |_| true,
        &bands,
        900.0,
        100.0,
    );
    assert_eq!(waterfall, vec![1, 2], "Waterfall 必须按 owner_band 去重并用视口裁剪掉 ix3");
    let wf_paths = vec![gallery[1].clone(), gallery[2].clone()];
    assert!(record(
        &mut cache,
        &mut surface,
        VisibleRangePhase::Prepaint,
        AppSpace::Gallery,
        1,
        "g",
        1..2,
        wf_paths.clone(),
        true,
    ));
    assert_eq!(surface.active_paths(), wf_paths.as_slice());
    assert_eq!(surface.last_gallery_path_count(), 2);

    let rows = rendered_range_indices(
        AppSpace::Gallery,
        ViewMode::Rows,
        1..2,
        5,
        10,
        4,
        |_| true,
        &[],
        0.0,
        0.0,
    );
    assert_eq!(rows, vec![0, 1, 2, 3]);
    let row_paths: Vec<PathBuf> = rows.iter().map(|ix| gallery[*ix].clone()).collect();
    assert!(record(
        &mut cache,
        &mut surface,
        VisibleRangePhase::Prepaint,
        AppSpace::Gallery,
        1,
        "g",
        1..2,
        row_paths.clone(),
        true,
    ));
    assert_eq!(surface.active_paths(), row_paths.as_slice());

    // 最后一行 len1 且 start != 0：不得误判成 measure 合成 0..1。
    let tail = rendered_range_indices(
        AppSpace::Gallery,
        ViewMode::Rows,
        2..3,
        4,
        5,
        4,
        |_| true,
        &[],
        0.0,
        0.0,
    );
    assert_eq!(tail, vec![4]);
    assert!(record(
        &mut cache,
        &mut surface,
        VisibleRangePhase::Prepaint,
        AppSpace::Gallery,
        1,
        "g",
        2..3,
        vec![gallery[4].clone()],
        true,
    ));
    assert_eq!(surface.active_paths(), std::slice::from_ref(&gallery[4]));

    // 单项 List + 真实 0..1（形状与 measure 相同但 phase=Prepaint）不得被误伤。
    let list = rendered_range_indices(
        AppSpace::Gallery,
        ViewMode::List,
        1..2,
        3,
        1,
        1,
        |_| true,
        &[],
        0.0,
        0.0,
    );
    assert_eq!(list, vec![0]);
    assert!(record(
        &mut cache,
        &mut surface,
        VisibleRangePhase::Prepaint,
        AppSpace::Gallery,
        1,
        "g",
        1..2,
        vec![gallery[0].clone()],
        true,
    ));
    assert_eq!(surface.active_paths(), std::slice::from_ref(&gallery[0]));
    let single_bands = vec![vec![CardPos { ix: 0, x: 0.0, y: 0.0, h: 100.0 }]];
    let single = rendered_range_indices(
        AppSpace::Gallery,
        ViewMode::Waterfall,
        0..1,
        1,
        1,
        1,
        |_| true,
        &single_bands,
        0.0,
        100.0,
    );
    assert_eq!(single, vec![0]);
    assert!(record(
        &mut cache,
        &mut surface,
        VisibleRangePhase::Prepaint,
        AppSpace::Gallery,
        1,
        "g",
        0..1,
        vec![gallery[0].clone()],
        true,
    ));
    assert_eq!(surface.last_gallery_path_count(), 1);

    // Clips 几何：按 has_cover 过滤行 0 与末行哨兵。
    let clips = rendered_range_indices(
        AppSpace::Clips,
        ViewMode::Rows,
        1..3,
        5,
        3,
        1,
        |ix| ix != 1,
        &[],
        0.0,
        0.0,
    );
    assert_eq!(clips, vec![0]);
    assert!(record(
        &mut cache,
        &mut surface,
        VisibleRangePhase::Prepaint,
        AppSpace::Clips,
        1,
        "clips-key",
        1..3,
        vec![clip_path(0)],
        false,
    ));
    assert_eq!(surface.active_paths(), std::slice::from_ref(&clip_path(0)));
    assert_eq!(surface.last_gallery_path_count(), 1, "Clips 渲染不得覆盖主图库最后首屏");
}

/// 生产入口约束守卫：真实渲染/切换点必须调用被行为测试覆盖的同一生产函数。
#[test]
fn repair_production_entrypoints_are_pinned() {
    let source = |rel: &str| {
        std::fs::read_to_string(format!("{}/{rel}", env!("CARGO_MANIFEST_DIR")))
            .unwrap_or_else(|err| panic!("read {rel}: {err}"))
    };
    let window = source("src/app/window_state.rs");
    assert!(window.contains("apply_space_switch_state("));
    assert!(!window.contains("replace_scroll_handle_for_space("));
    let switch_src = source("src/state/space_switch.rs");
    assert!(switch_src.contains("on_space_switch("));
    assert!(switch_src.contains("replace_scroll_handle_for_space("));
    assert!(switch_src.contains("apply_protection_tiers("));
    let workspace = source("src/ui/content/workspace.rs");
    assert!(workspace.contains("VisibleRangeProbe::new("));
    assert!(!workspace.contains("record_rendered_surface_paths("));
    assert!(!workspace.contains("record_prepaint_visible_range("));
    let probe = source("src/ui/visible_range_probe.rs");
    assert!(probe.contains("record_prepaint_visible_range("));
    let tiles = source("src/ui/content/tiles.rs");
    let rows = source("src/ui/content/rows.rs");
    assert!(tiles.contains("thumb_slot_plan(") && tiles.contains("layer.show_backdrop"));
    assert!(rows.contains("thumb_slot_plan(") && rows.contains("layer.show_backdrop"));
    let detail = source("src/ui/detail_view.rs");
    assert!(detail.contains("preview_card_underlay_plan("));
    assert!(!detail.contains("asset_img(underlay"));
    let preview = source("src/app/preview_assets.rs");
    assert!(preview.contains("ready_preview_state("));
    let cards = source("src/ui/quiet_gallery/cards.rs");
    assert!(cards.contains("quiet_card_fade_plan("));
    assert!(!cards.contains("quiet_ready_image("));
}
