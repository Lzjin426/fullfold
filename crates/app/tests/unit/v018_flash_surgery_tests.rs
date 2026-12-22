//! v0.1.8 剪藏切回图像闪烁拔根修复的三道硬考卷（挂载于 `image_cache.rs`）。
//!
//! 测试直接驱动生产状态机、真实有界缓存与滚动/空间切换入口，不读真实图库或配置。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::{RenderImage, Resource, point, px};

use crate::AppSpace;
use crate::state::collection::CollectionState;
use crate::state::image_surface::ImageSurfaceState;
use crate::state::presentation::QuietCardFadeTracker;
use crate::state::thumb_cache::ThumbCache;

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

fn apply_tiers(
    cache: &mut super::BudgetedImageCache,
    surface: &ImageSurfaceState,
    library_generation: u64,
) {
    let tiers = surface.protection_tiers(library_generation);
    cache.apply_protection_tiers(tiers.active_paths, tiers.revisit_paths);
}

/// 考卷 1：真实 `set_space(Gallery → Clips → Gallery)` 状态机链路 + 回访保留回收 + 滚动句柄隔离。
#[test]
fn exam1_gallery_revisit_survives_clips_eviction_and_restores_first_frame_ready() {
    let budget = super::IMAGE_BUDGET_BYTES;
    let cap = super::IMAGE_ENTRY_CAP;
    let mut cache = super::BudgetedImageCache::with_limits(budget, cap);
    let mut surface = ImageSurfaceState::default();
    let library_generation = 1u64;

    // Gallery 首屏 16 张 + 其余暖缓存填满到预算临界。
    let gallery: Vec<PathBuf> = (0..16).map(gallery_path).collect();
    let filler_count = budget / MB - gallery.len();
    for i in 0..filler_count {
        cache.v018_insert_ready(
            &format!("/lib/cache/thumbs/filler-{i}-512.jpg"),
            MB,
            ready_image(),
        );
    }
    let mut gallery_arcs = Vec::new();
    for path in &gallery {
        let arc = ready_image();
        cache.v018_insert_ready(path.to_str().expect("utf8"), MB, arc.clone());
        gallery_arcs.push(arc);
    }
    surface.record_rendered(
        AppSpace::Gallery,
        library_generation,
        "gallery-key",
        gallery.clone(),
        true,
        ACTIVE_MAX,
    );
    apply_tiers(&mut cache, &surface, library_generation);
    assert!(cache.v018_bytes() <= budget, "热身阶段总字节不得超预算");
    assert!(cache.v018_entries_len() <= cap, "热身阶段条目数不得超上限");

    // 真实切空间状态机：Gallery → Clips，冻结 Gallery 最后真实首屏为回访保留集。
    let to_clips = surface.on_space_switch(
        AppSpace::Gallery,
        AppSpace::Clips,
        library_generation,
        "gallery-key",
        "clips-key",
        Vec::new(),
        ACTIVE_MAX,
        true,
    );
    assert_eq!(to_clips.revisit_paths, gallery, "离开 Gallery 必须冻结最后真实首屏");
    cache.apply_protection_tiers(to_clips.active_paths, to_clips.revisit_paths);

    // Clips 连续滚动加载 64 张不同 512 封面，触发主池 LRU 压力；回访首屏零淘汰。
    for i in 0..64usize {
        let start = i.saturating_sub(7);
        let visible: Vec<PathBuf> = (start..i).map(clip_path).collect();
        surface.record_rendered(
            AppSpace::Clips,
            library_generation,
            "clips-key",
            visible,
            false,
            ACTIVE_MAX,
        );
        apply_tiers(&mut cache, &surface, library_generation);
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
    assert!(cache.v018_bytes() <= budget);
    assert!(cache.v018_entries_len() <= cap);

    // 真实切回：Clips → Gallery，首帧先保护并 100% 位图就绪命中。
    let back = surface.on_space_switch(
        AppSpace::Clips,
        AppSpace::Gallery,
        library_generation,
        "",
        "gallery-key",
        Vec::new(),
        ACTIVE_MAX,
        true,
    );
    assert_eq!(back.revisit_paths, gallery, "切回 Gallery 仍识别当前代际回访保留");
    assert_eq!(back.active_paths, gallery, "切回 Gallery 首帧先保护回访首屏");
    cache.apply_protection_tiers(back.active_paths, back.revisit_paths);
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

    // 源文件版本 / 路径失效：统一清理过期回访键。
    let dead = gallery[3].clone();
    surface.invalidate_paths(std::slice::from_ref(&dead));
    cache.forget_protection_paths(std::slice::from_ref(&dead));
    assert!(
        !surface
            .gallery_revisit()
            .is_some_and(|reserve| reserve.paths.contains(&dead)),
        "失效路径必须从回访保留集移除"
    );
    assert!(!cache.v018_revisit_contains(&dead), "失效路径必须清理缓存回访键");
    assert!(cache.v018_bytes() <= budget);
    assert!(cache.v018_entries_len() <= cap);

    // 后台冷缩：回访键随被逐出条目回收，总字节/条目数仍严守上限。
    let mut cold_cache = super::BudgetedImageCache::with_limits(
        super::IMAGE_BUDGET_BYTES,
        super::IMAGE_ENTRY_CAP,
    );
    let mut cold_surface = ImageSurfaceState::default();
    let p1 = PathBuf::from("/lib/cache/thumbs/cold-1-512.jpg");
    let p2 = PathBuf::from("/lib/cache/thumbs/cold-2-512.jpg");
    cold_cache.v018_insert_ready(p1.to_str().expect("utf8"), 21 * MB, ready_image());
    cold_cache.v018_insert_ready(p2.to_str().expect("utf8"), 10 * MB, ready_image());
    cold_surface.record_rendered(
        AppSpace::Gallery,
        7,
        "cold-key",
        vec![p1.clone(), p2.clone()],
        true,
        ACTIVE_MAX,
    );
    let cold_switch = cold_surface.on_space_switch(
        AppSpace::Gallery,
        AppSpace::Clips,
        7,
        "cold-key",
        "clips-key",
        Vec::new(),
        ACTIVE_MAX,
        true,
    );
    cold_cache.apply_protection_tiers(cold_switch.active_paths, cold_switch.revisit_paths);
    let removed = cold_cache.v018_cold_evict();
    assert!(removed > 0, "后台冷缩必须真实回收冷条目");
    assert!(
        cold_cache.v018_bytes() <= super::COLD_SHRINK_BUDGET_BYTES,
        "冷缩后总字节必须压回低水位"
    );
    let kept_revisit = cold_cache.revisit_paths_present();
    cold_surface.retain_gallery_revisit_only(&kept_revisit);
    assert!(!cold_cache.v018_revisit_contains(&p1), "被冷缩逐出的回访条目必须清理回访键");
    assert!(
        !cold_surface
            .gallery_revisit()
            .is_some_and(|reserve| reserve.paths.contains(&p1)),
        "后台冷缩必须同步清理回访状态过期键"
    );
    assert!(
        cold_cache.v018_entries_len() <= super::COLD_SHRINK_ENTRY_CAP,
        "冷缩后条目数不得超低水位上限"
    );

    // 换库 / 快速 A→B→A：只认当前库代际，旧回访键整体回收。
    let mut gen_surface = ImageSurfaceState::default();
    gen_surface.record_rendered(
        AppSpace::Gallery,
        11,
        "g",
        vec![gallery_path(0)],
        true,
        ACTIVE_MAX,
    );
    gen_surface.on_space_switch(
        AppSpace::Gallery,
        AppSpace::Clips,
        11,
        "g",
        "c",
        Vec::new(),
        ACTIVE_MAX,
        true,
    );
    assert!(gen_surface.gallery_revisit().is_some());
    let stale_return = gen_surface.on_space_switch(
        AppSpace::Clips,
        AppSpace::Gallery,
        12,
        "",
        "g",
        Vec::new(),
        ACTIVE_MAX,
        true,
    );
    assert!(stale_return.revisit_paths.is_empty(), "旧库代际回访键不得被新代际识别");
    assert!(stale_return.active_paths.is_empty());
    let mut lib_cache = super::BudgetedImageCache::with_limits(budget, cap);
    lib_cache.v018_insert_ready(gallery_path(0).to_str().expect("utf8"), MB, ready_image());
    let lib_clips = gen_surface.on_space_switch(
        AppSpace::Gallery,
        AppSpace::Clips,
        12,
        "g",
        "c",
        Vec::new(),
        ACTIVE_MAX,
        true,
    );
    lib_cache.apply_protection_tiers(lib_clips.active_paths, lib_clips.revisit_paths);
    assert_eq!(lib_cache.v018_revisit_count(), 0, "换库不得残留旧回访键");
    lib_cache.v018_drain_for_clear();
    gen_surface.clear_for_library();
    assert!(gen_surface.gallery_revisit().is_none());
    assert_eq!(lib_cache.v018_entries_len(), 0);
    assert_eq!(lib_cache.v018_revisit_count(), 0);
}

/// 考卷 1 附：切空间恢复偏移必须使用新句柄，上一表面残留 deferred scroll 不得污染首帧。
#[test]
fn exam1_scroll_handle_is_isolated_across_space_switch() {
    let mut collection = CollectionState::empty_for_test();
    collection.list_handle.set_offset(point(px(0.), px(-240.)));
    let old_handle = collection.list_handle.clone();
    collection.replace_scroll_handle_for_space(AppSpace::Clips);
    assert_eq!(old_handle.offset().y.as_f32(), -240.0, "旧句柄偏移不受影响");
    assert_eq!(
        collection.list_handle.offset().y.as_f32(),
        0.0,
        "新空间必须从全新滚动句柄开始，丢弃旧 deferred scroll"
    );
    collection.pending_scroll_restore = Some(480.0);
    collection.reset_scroll_pending = true;
    collection.apply_layout_rebuild_scroll_offset();
    assert_eq!(
        collection.list_handle.offset().y.as_f32(),
        -480.0,
        "首帧恢复偏移精确落到新句柄"
    );
}

/// 考卷 2：ThumbCache 有路径但位图未就绪（path hit + bitmap miss）不得撤底色/跳过揭示。
#[test]
fn exam2_path_hit_bitmap_miss_keeps_backdrop_until_bitmap_ready() {
    let id = "cap_exam2";
    let path = PathBuf::from("/lib/cache/thumbs/cap_exam2-new-512.jpg");
    let old_path = PathBuf::from("/lib/cache/thumbs/cap_exam2-old-512.jpg");

    let mut thumbs = ThumbCache::default();
    thumbs.insert(id.to_string(), 512, path.clone());
    let mut cache = super::BudgetedImageCache::with_limits(8 * MB, 64);
    cache.v018_insert_pending(path.to_str().expect("utf8"));

    // 路径命中（ThumbCache 有路径），但位图仍是解码中。
    assert_eq!(thumbs.peek(id, 512).as_deref(), Some(path.as_path()));
    assert!(matches!(
        cache.readiness_for_path(&path),
        super::ImageReadiness::Pending
    ));
    let pending_plan = cache.thumb_presentation(Some(&path), None);
    assert!(pending_plan.show_backdrop, "有路径但位图冷必须保留占位底色");
    assert!(!pending_plan.current_ready);
    assert!(pending_plan.current_image.is_none());
    assert!(!pending_plan.reveal_ready(), "解码完成前不得提前跳过揭示/淡入");

    // 同图旧路径仍有可画位图时继续画旧图，等新位图就绪后原子替换。
    let old_arc = ready_image();
    cache.v018_insert_ready(old_path.to_str().expect("utf8"), 256 * 1024, old_arc.clone());
    let pending_with_old = cache.thumb_presentation(Some(&path), Some(&old_path));
    assert!(pending_with_old.show_backdrop, "旧图过渡期间仍保留底色");
    assert!(!pending_with_old.current_ready);
    assert!(
        pending_with_old
            .fallback_image
            .as_ref()
            .is_some_and(|image| Arc::ptr_eq(image, &old_arc)),
        "有同图旧可画位图必须继续绘制旧图"
    );

    // 异步解码完成：当帧即撤底色、直接满亮出图且不再淡入。
    let new_arc = ready_image();
    cache.v018_complete_ready(path.to_str().expect("utf8"), 512 * 1024, new_arc.clone());
    assert!(matches!(
        cache.readiness_for_path(&path),
        super::ImageReadiness::Ready(_)
    ));
    let ready_plan = cache.thumb_presentation(Some(&path), Some(&old_path));
    assert!(!ready_plan.show_backdrop, "位图就绪当帧必须撤回占位底色");
    assert!(ready_plan.current_ready);
    assert!(ready_plan.reveal_ready(), "位图就绪当帧直接揭示，不再多余淡入");
    assert!(
        ready_plan
            .current_image
            .as_ref()
            .is_some_and(|image| Arc::ptr_eq(image, &new_arc)),
        "就绪当帧使用新位图原子替换旧图"
    );
    assert!(ready_plan.fallback_image.is_none());

    // 加载失败：稳定持久占位，不露出空洞也不误判就绪。
    let bad = PathBuf::from("/lib/cache/thumbs/bad-512.jpg");
    cache.v018_insert_failed(bad.to_str().expect("utf8"));
    assert!(matches!(
        cache.readiness_for_path(&bad),
        super::ImageReadiness::Failed
    ));
    let failed_plan = cache.thumb_presentation(Some(&bad), None);
    assert!(failed_plan.show_backdrop, "加载失败必须转稳定持久占位");
    assert!(!failed_plan.current_ready);
    assert!(!failed_plan.reveal_ready());
    assert!(failed_plan.current_image.is_none());
}

/// 考卷 3：预览底垫复用主池热图 Arc + 透明格式真主图就绪原子撤底垫 + Quiet 复挂不重播淡入。
#[test]
fn exam3_preview_borrows_main_pool_hot_thumb_and_quiet_remount_skips_fade() {
    let thumb = PathBuf::from("/lib/cache/thumbs/cap_exam3-512.jpg");
    let png_main = PathBuf::from("/lib/files/orig.png");
    let webp_main = PathBuf::from("/lib/files/orig.webp");
    let mut main_cache = super::BudgetedImageCache::with_limits(
        super::IMAGE_BUDGET_BYTES,
        super::IMAGE_ENTRY_CAP,
    );
    let reader_cache = super::BudgetedImageCache::with_limits(
        super::READER_IMAGE_BUDGET_BYTES,
        super::READER_IMAGE_ENTRY_CAP,
    );
    let arc = ready_image();
    main_cache.v018_insert_ready(thumb.to_str().expect("utf8"), MB, arc.clone());

    match crate::preview_underlay_plan(false, Some(&thumb), &main_cache) {
        crate::PreviewUnderlayPlan::MainPool(image) => {
            assert!(Arc::ptr_eq(&image, &arc), "预览底垫必须直接复用主池就绪 512 Arc");
        }
        crate::PreviewUnderlayPlan::None => panic!("主池热图必须能直接作为预览底垫"),
    }
    assert!(
        matches!(
            reader_cache.readiness_for_path(&thumb),
            super::ImageReadiness::Missing
        ),
        "底垫复用不得触发 reader 池按路径冷解码"
    );
    assert_eq!(main_cache.v018_entries_len(), 1, "只读查询不得触发额外加载");

    // 透明 PNG/WebP：真主图就绪即原子撤底垫，避免透出下方模糊底。
    for main_path in [&png_main, &webp_main] {
        assert!(
            matches!(
                crate::preview_underlay_plan(true, Some(&thumb), &main_cache),
                crate::PreviewUnderlayPlan::None
            ),
            "真主图就绪必须原子撤底垫：{}",
            main_path.display()
        );
    }
    // 主池没有就绪热图时不得退回 reader 池按路径冷解码。
    let cold_thumb = PathBuf::from("/lib/cache/thumbs/cold-512.jpg");
    assert!(matches!(
        crate::preview_underlay_plan(false, Some(&cold_thumb), &main_cache),
        crate::PreviewUnderlayPlan::None
    ));

    // Quiet/外部库：同一业务键 + 路径版本首次可画播放一次 160ms 淡入；热图复挂直接满 alpha。
    let mut tracker = QuietCardFadeTracker::default();
    let t0 = web_time::Instant::now();
    let path_v1 = PathBuf::from("/quiet/thumbs/alice-1-512.jpg");
    let path_v2 = PathBuf::from("/quiet/thumbs/alice-2-512.jpg");
    assert!(!tracker.should_animate("qg:alice", Some(&path_v1), false, t0));
    assert!(
        tracker.should_animate("qg:alice", Some(&path_v1), true, t0),
        "首次可画必须播放淡入"
    );
    assert!(
        tracker.should_animate(
            "qg:alice",
            Some(&path_v1),
            true,
            t0 + Duration::from_millis(40)
        ),
        "淡入未完成期间必须保持同一动画元素"
    );
    assert!(
        !tracker.should_animate(
            "qg:alice",
            Some(&path_v1),
            true,
            t0 + Duration::from_millis(200)
        ),
        "160ms 淡入完成后结束动画"
    );
    assert!(
        !tracker.should_animate(
            "qg:alice",
            Some(&path_v1),
            true,
            t0 + Duration::from_millis(500)
        ),
        "已展示过的热图复挂必须直接满 alpha"
    );
    assert!(
        tracker.should_animate(
            "qg:alice",
            Some(&path_v2),
            true,
            t0 + Duration::from_millis(500)
        ),
        "路径版本变化视为首次可画并重播淡入"
    );
    tracker.clear();
    assert!(
        tracker.should_animate(
            "qg:alice",
            Some(&path_v1),
            true,
            t0 + Duration::from_millis(600)
        ),
        "换库/清空后重新首播"
    );
}
