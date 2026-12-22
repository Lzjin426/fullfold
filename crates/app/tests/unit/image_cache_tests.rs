//! 图片缓存预算、异步记账与冷收缩单测（挂载于 `image_cache.rs`）。

use std::path::PathBuf;

use gpui_kit::Resource;

impl super::BudgetedImageCache {
    /// 测试专用：跳过 GPUI 图片句柄，直接按已知解码字节数插入一个条目，
    /// 走与 `load` 相同的钉住/淘汰规则。
    fn insert_fake(&mut self, path: &str, bytes: usize) -> Resource {
        let resource = Resource::from(PathBuf::from(path));
        self.entries.insert(
            resource.clone(),
            super::Entry {
                item: None,
                bytes,
                test_decoded_bytes: None,
                test_ready_image: None,
                test_failed: false,
            },
        );
        self.bytes = self.bytes.saturating_add(bytes);
        if self.is_oversize_entry(&resource) {
            self.pin(&resource);
        } else {
            self.touch(&resource);
        }
        self.take_evictions();
        resource
    }

    /// 测试专用：模拟一张刚插入时正在异步解码（bytes=0）的条目。
    fn insert_fake_pending(&mut self, path: &str) -> Resource {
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

    /// 测试专用：模拟异步解码完成并回报真实解码字节数（不经过下一次 `load`）。
    fn complete_fake_decode(&mut self, resource: &Resource, bytes: usize) {
        if let Some(entry) = self.entries.get_mut(resource) {
            entry.test_decoded_bytes = Some(bytes);
        }
    }

    fn reconcile(&mut self) {
        let _ = self.reconcile_pending();
    }

    fn pin_visible_path(&mut self, path: &str) {
        let resource = Resource::from(PathBuf::from(path));
        self.pin_visible(&resource);
    }

    fn cold_evict(&mut self) -> usize {
        self.take_cold_evictions().len()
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
    // 46 MP 原图解码约 178 MB，超过 72 MB 整体预算：必须钉住。
    // 否则每来一张缩略图都会把它挤出缓存，预览大图时反复重解码（主图不显示）。
    let mut cache = super::BudgetedImageCache::with_limits(72 * 1024 * 1024, 360);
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
    let mut cache = super::BudgetedImageCache::with_limits(72 * 1024 * 1024, 360);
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
    assert_eq!(super::WEB_IMAGE_BUDGET_BYTES, 64 * 1024 * 1024);
    assert_eq!(super::WEB_IMAGE_ENTRY_CAP, 96);
    #[cfg(target_family = "wasm")]
    {
        assert_eq!(super::IMAGE_BUDGET_BYTES, super::WEB_IMAGE_BUDGET_BYTES);
        assert_eq!(super::IMAGE_ENTRY_CAP, super::WEB_IMAGE_ENTRY_CAP);
    }
    #[cfg(not(target_family = "wasm"))]
    {
        assert_eq!(super::IMAGE_BUDGET_BYTES, 72 * 1024 * 1024);
        assert_eq!(super::IMAGE_ENTRY_CAP, 360);
    }
    let cache = super::BudgetedImageCache::new(super::IMAGE_BUDGET_BYTES);
    assert_eq!(cache.budget, super::IMAGE_BUDGET_BYTES);
    assert_eq!(cache.entry_cap, super::IMAGE_ENTRY_CAP);
}

#[test]
fn web_budget_and_entry_cap_evict_immediately() {
    let web_budget = super::WEB_IMAGE_BUDGET_BYTES;
    let web_cap = super::WEB_IMAGE_ENTRY_CAP;
    // 条目上限 96：每张 32 KB，120 张总字节远小于 64 MB，只能靠条数淘汰。
    let mut cache = super::BudgetedImageCache::with_limits(web_budget, web_cap);
    for i in 0..120 {
        cache.insert_fake(&format!("/lib/thumb-{i}.jpg"), 32 * 1024);
    }
    assert_eq!(cache.entries.len(), web_cap);
    assert_eq!(cache.order.len(), web_cap);
    assert!(cache.bytes <= web_budget);

    // 字节预算 64 MB：96 × 1 MB = 96 MB，必须立刻淘汰到预算内（保留 64 张）。
    let mut cache = super::BudgetedImageCache::with_limits(web_budget, web_cap);
    for i in 0..web_cap {
        cache.insert_fake(&format!("/lib/full-{i}.jpg"), 1024 * 1024);
    }
    assert!(cache.bytes <= web_budget);
    assert_eq!(cache.entries.len(), 64);
    assert_eq!(cache.entries.len(), cache.order.len());
}
#[test]
fn desktop_budget_evicts_at_72mb_and_360_entries() {
    #[cfg(not(target_family = "wasm"))]
    {
        let budget = super::IMAGE_BUDGET_BYTES;
        let cap = super::IMAGE_ENTRY_CAP;
        assert_eq!(budget, 72 * 1024 * 1024);
        assert_eq!(cap, 360);

        // 条目上限 360：每张 1 KB，400 张总字节远小于预算，只能靠条数淘汰。
        let mut cache = super::BudgetedImageCache::new(budget);
        for i in 0..400 {
            cache.insert_fake(&format!("/lib/small-{i}.jpg"), 1024);
        }
        assert_eq!(cache.entries.len(), cap);
        assert_eq!(cache.order.len(), cap);

        // 字节预算 72 MB：73 张 1 MB 缩略图，必须立刻压回 72 MB 内。
        let mut cache = super::BudgetedImageCache::new(budget);
        for i in 0..73 {
            cache.insert_fake(&format!("/lib/thumb-{i}.jpg"), 1024 * 1024);
        }
        assert!(cache.bytes <= budget, "缓存字节应被压回 72 MB 预算内");
        assert_eq!(cache.entries.len(), 72);
        assert_eq!(cache.order.len(), 72);
    }
}

#[test]
fn async_decode_completed_after_scroll_is_accounted_not_zero() {
    // 异步解码：插入时 bytes=0；即使图片已滚走、不再有下一次 load，
    // 只要解码完成就必须按真实字节数补记账，防止 0 字节条目绕过预算。
    let mut cache = super::BudgetedImageCache::with_limits(100 * 1024 * 1024, 360);
    let a = cache.insert_fake_pending("/lib/a.jpg");
    let b = cache.insert_fake_pending("/lib/b.jpg");
    let c = cache.insert_fake_pending("/lib/c.jpg");
    assert_eq!(cache.bytes, 0);
    cache.complete_fake_decode(&a, 40 * 1024 * 1024);
    cache.complete_fake_decode(&b, 40 * 1024 * 1024);
    cache.complete_fake_decode(&c, 40 * 1024 * 1024);
    // 核对完成态：三张异步解码必须按真实字节完整入账（不再停在 0 字节）。
    cache.reconcile();
    assert_eq!(cache.bytes, 120 * 1024 * 1024);
    assert!(cache.pending_bytes.is_empty());
    // 下一次任意淘汰/加载触发预算检查：120 MB 真实占用必须按 LRU 压回 100 MB 内。
    let evicted = cache.take_evictions();
    assert_eq!(evicted.len(), 1, "100 MB 预算下 120 MB 需淘汰 1 张");
    assert_eq!(cache.bytes, 80 * 1024 * 1024, "应只保留最新两张共 80 MB");
    assert!(!cache.contains(&a), "最旧的冷条目必须被预算淘汰");
    assert!(cache.contains(&b));
    assert!(cache.contains(&c));

    // 新条目触发 load 的 trim 时，同样会把已完成的异步条目计入预算。
    let d = cache.insert_fake_pending("/lib/d.jpg");
    cache.complete_fake_decode(&d, 40 * 1024 * 1024);
    let evicted = cache.take_evictions();
    assert_eq!(evicted.len(), 1, "100 MB 预算下 120 MB 需淘汰 1 张");
    assert_eq!(cache.bytes, 80 * 1024 * 1024);
}

#[test]
fn cold_shrink_keeps_pinned_and_recent_entries_at_low_water() {
    let mut cache = super::BudgetedImageCache::new(super::IMAGE_BUDGET_BYTES);
    let pinned = cache.insert_fake("/lib/huge-original.jpg", 200 * 1024 * 1024);
    assert_eq!(cache.pinned_resource(), Some(&pinned));
    // 20 张各 4 MB（共 80 MB，超出 72 MB 预算会先淘汰到 72 MB 内）。
    let mut recent = Vec::new();
    for i in 0..18 {
        recent.push(cache.insert_fake(&format!("/lib/thumb-{i}.jpg"), 4 * 1024 * 1024));
    }
    let evictable = |c: &super::BudgetedImageCache| c.bytes.saturating_sub(c.pinned_bytes());
    assert!(evictable(&cache) <= super::IMAGE_BUDGET_BYTES);
    let before_len = cache.entries.len();
    let removed = cache.cold_evict();
    assert!(removed > 0, "后台收缩必须真的释放冷条目");
    assert!(evictable(&cache) <= super::COLD_SHRINK_BUDGET_BYTES);
    assert!(cache.order.len() <= super::COLD_SHRINK_ENTRY_CAP);
    assert!(cache.contains(&pinned), "钉住的当前大图不能在冷收缩时被丢弃");
    let latest = recent.last().unwrap();
    assert!(cache.contains(latest), "最近使用的视口条目应保留");
    assert!(cache.entries.len() < before_len);
    // 二次收缩已到低水位，不再继续驱逐。
    assert_eq!(cache.cold_evict(), 0);
}

#[test]
fn async_oversize_decode_is_pinned_when_reconciled_before_trim() {
    // 115 MiB 原图异步解码完成时，若先被 reconcile 记账却没有钉住，
    // 同帧后续缩略图 load 触发的 trim 会把它当最旧项淘汰，导致每帧重解码、画面持续抖动。
    let mut cache = super::BudgetedImageCache::with_limits(72 * 1024 * 1024, 360);
    let original = cache.insert_fake_pending("/lib/dress-6720x4480.jpg");
    cache.complete_fake_decode(&original, 120_422_400);
    cache.reconcile();
    assert_eq!(cache.pinned_resource(), Some(&original));
    assert!(cache.contains(&original), "异步解码完成的超预算原图必须立即钉住");

    // 后续缩略图加载的 trim 不能再把它淘汰。
    let thumb = cache.insert_fake("/lib/filmstrip-512.jpg", 786_432);
    assert!(cache.contains(&original));
    assert!(cache.contains(&thumb));
}

#[test]
fn visible_original_under_budget_survives_thumbnails_and_releases_on_switch() {
    // 3525×5280 原图解码 74,448,000 B，略小于 72 MiB 预算，但加上底垫缩略图与
    // 胶片条就超预算；未钉住时每帧被挤出、退回模糊缩略图并无限重绘。
    let mut cache = super::BudgetedImageCache::with_limits(72 * 1024 * 1024, 360);
    cache.pin_visible_path("/lib/balloon-3525x5280.jpg");
    let original = cache.insert_fake("/lib/balloon-3525x5280.jpg", 74_448_000);
    assert_eq!(cache.pinned_resource(), Some(&original));

    // 底垫 512 缩略图 + 多张 256 胶片条缩略图：合计可淘汰字节仍被压回预算内。
    let underlay = cache.insert_fake("/lib/balloon-512.jpg", 700_416);
    let mut thumbs = Vec::new();
    for i in 0..7 {
        thumbs.push(cache.insert_fake(&format!("/lib/strip-{i}.jpg"), 196_608));
    }
    assert!(cache.contains(&original), "当前可见原图不能被缩略图挤出缓存");
    assert_eq!(cache.pinned_resource(), Some(&original));
    let evictable = cache.bytes.saturating_sub(cache.pinned_bytes());
    assert!(evictable <= super::IMAGE_BUDGET_BYTES);

    // 切到下一张：旧图退回普通 LRU，超预算时立即释放；同一时刻最多钉住一张。
    cache.pin_visible_path("/lib/next-visible.jpg");
    assert_ne!(cache.pinned_resource(), Some(&original));
    let evicted = cache.take_evictions();
    assert!(
        !cache.contains(&original),
        "切图后旧可见原图必须退出钉住并可被淘汰释放"
    );
    assert!(!evicted.is_empty());
    assert!(cache.contains(&underlay) || cache.contains(&thumbs[6]));
}

#[test]
fn transient_prev_texture_stays_pinned_until_fade_done() {
    // 切图淡出期间旧纹理必须暂留 97ms：即便新图插入触发预算裁剪也不能把旧图淘汰。
    let mut cache = super::BudgetedImageCache::with_limits(100, 16);
    let old = cache.insert_fake("/lib/old-original.jpg", 60);
    cache.retain_transient(Some(&old));
    let next = cache.insert_fake("/lib/new-original.jpg", 60);
    assert!(cache.contains(&old), "淡出未完成前旧纹理必须保留");
    assert!(cache.contains(&next));
    // 淡出完成解除暂留后，旧图回到可淘汰队列；后续压力可正常回收，绝不永久钉住。
    cache.retain_transient(None);
    let third = cache.insert_fake("/lib/third.jpg", 60);
    assert!(cache.contains(&third));
    assert!(!cache.contains(&old), "暂留释放后旧图应按预算回收");
}

#[test]
fn clear_drains_entries_order_pins_pending_and_accounting() {
    let mut cache = super::BudgetedImageCache::with_limits(100, 16);
    cache.insert_fake("/lib/plain.jpg", 40);
    cache.insert_fake_pending("/lib/loading.jpg");
    let big = cache.insert_fake("/lib/huge.jpg", 200);
    assert_eq!(cache.pinned_resource(), Some(&big));
    cache.retain_transient(Some(&big));
    assert!(!cache.entries.is_empty());

    let drained = cache.drain_for_clear();

    assert_eq!(drained.len(), 3, "全部条目都应被取出供释放纹理");
    assert!(cache.entries.is_empty(), "已解码条目表必须清空");
    assert!(cache.order.is_empty(), "LRU 顺序必须清空");
    assert!(cache.pending_bytes.is_empty(), "在途解码记账必须清空");
    assert!(cache.pinned.is_none() && cache.pinned_aux.is_none(), "钉住引用必须清空");
    assert_eq!(cache.bytes, 0, "字节记账必须归零");
    assert!(!cache.should_evict());

    // 清理后仍可正常插入并继续受预算约束。
    let fresh = cache.insert_fake("/lib/fresh.jpg", 30);
    assert!(cache.contains(&fresh));
    assert_eq!(cache.bytes, 30);
}

#[test]
fn protected_gallery_thumbs_survive_clips_eviction_pressure_within_budget() {
    // 可见 Gallery 512 缩略图保留区从主预算内划出额度：Clips 连续解码只淘汰其余条目，
    // 保留区纹理不被挤出，总字节/条数仍不突破预算红线。
    let mut cache = super::BudgetedImageCache::with_limits(120, 16);
    let gallery_thumb = "/lib/cache/thumbs/gallery-512.jpg";
    cache.set_protected_paths(vec![PathBuf::from(gallery_thumb)]);
    let kept = cache.insert_fake(gallery_thumb, 60);
    let mut latest = None;
    for i in 0..3 {
        latest = Some(cache.insert_fake(&format!("/lib/clips/thumb-{i}.jpg"), 60));
    }
    assert!(cache.contains(&kept), "Gallery 可见缩略图不得被 Clips 解码挤出缓存");
    assert!(cache.contains(latest.as_ref().unwrap()), "最新 Clips 条目应保留（可淘汰额度 60）");
    assert!(cache.bytes <= 120, "保留区额度计入主预算，总字节不得超限");
    let evictable = cache.bytes.saturating_sub(60);
    assert!(evictable <= 60, "保留区之外的可淘汰字节仍须压回剩余预算内");

    // 解除保留后回到普通 LRU，可被后续压力正常回收。
    cache.set_protected_paths(Vec::new());
    cache.take_evictions();
    let _ = cache.insert_fake("/lib/clips/extra.jpg", 60);
    assert!(!cache.contains(&kept), "解除保留后旧纹理应可被 LRU 回收");
    assert!(cache.bytes <= 120);

    // 冷收缩（后台长闲置）不豁免保留区，按低水位回收，但仍保留钉住大图语义。
    let mb = 1024 * 1024;
    let mut cold = super::BudgetedImageCache::with_limits(30 * mb, 16);
    cold.set_protected_paths(vec![PathBuf::from(gallery_thumb)]);
    let protected_20mb = cold.insert_fake(gallery_thumb, 20 * mb);
    let _other = cold.insert_fake("/lib/clips/other.jpg", 10 * mb);
    assert!(cold.bytes <= 30 * mb);
    assert!(cold.cold_evict() > 0);
    assert!(
        cold.bytes <= super::COLD_SHRINK_BUDGET_BYTES,
        "冷收缩后总字节应压回低水位"
    );
    assert!(!cold.contains(&protected_20mb), "后台冷收缩不豁免保留区");
}

#[test]
fn clearing_cache_drops_protected_reservation() {
    let mut cache = super::BudgetedImageCache::with_limits(100, 16);
    cache.set_protected_paths(vec![PathBuf::from("/lib/gallery-512.jpg")]);
    cache.insert_fake("/lib/gallery-512.jpg", 60);
    cache.drain_for_clear();
    assert!(cache.protected.is_empty(), "清空缓存/换库时保留区必须一并清空");
}

#[test]
fn pinned_icloud_preview_survives_fifty_512_thumbnails_and_unpins_for_lru() {
    let mb = 1024 * 1024;
    let mut cache = super::BudgetedImageCache::with_limits(72 * mb, 360);
    // 高清 iCloud 预览（50 MB，未超单图预算，必须显式 pin 才不被缩略图挤出）。
    cache.pin_visible_path("/cache/apple-photos/previews/hero.jpg");
    let preview = cache.insert_fake("/cache/apple-photos/previews/hero.jpg", 50 * mb);
    assert_eq!(cache.pinned_resource(), Some(&preview));

    // 连续解码 50 张 1 MB 的 512 缩略图：总占用 100 MB 已超过 72 MB 预算，
    // 但钉住的当前预览必须 0 次被淘汰。
    for i in 0..50 {
        cache.insert_fake(&format!("/cache/thumbs/apple-512-{i}.jpg"), mb);
        assert!(
            cache.contains(&preview),
            "第 {i} 张缩略图把钉住的 iCloud 预览挤出了缓存"
        );
        assert_eq!(cache.pinned_resource(), Some(&preview));
    }
    assert!(cache.bytes > 72 * mb, "钉住项计入真实占用但豁免淘汰");
    assert!(cache.pinned_bytes() == 50 * mb);

    // 关闭预览unpin后回到普通 LRU（推入队首），下一次裁剪正常回收。
    cache.unpin_visible();
    assert_eq!(cache.pinned_resource(), None);
    let evicted = cache.take_evictions();
    assert!(!evicted.is_empty(), "unpin 后超预算必须触发裁剪");
    assert!(!cache.contains(&preview), "unpin 后预览应可被 LRU 正常淘汰");
    assert!(cache.bytes <= 72 * mb);
}

#[test]
fn unpin_visible_respects_aux_and_missing_entries() {
    let mut cache = super::BudgetedImageCache::with_limits(100, 16);
    // 尚无 pin：幂等无副作用。
    cache.unpin_visible();
    assert_eq!(cache.pinned_resource(), None);

    // 淡出暂留中的旧图（pinned_aux）与当前 pin 是两套语义：
    let fading = cache.insert_fake("/lib/fading.jpg", 30);
    cache.retain_transient(Some(&fading));
    assert!(cache.order.iter().all(|key| key != &fading));
    let big = cache.insert_fake("/lib/big.jpg", 200);
    assert_eq!(cache.pinned_resource(), Some(&big));
    cache.unpin_visible();
    assert_eq!(cache.pinned_resource(), None);
    assert_eq!(cache.order.front(), Some(&big), "解除 pin 的条目回 LRU 队首");
    assert!(
        cache.order.iter().all(|key| key != &fading),
        "淡出暂留中的条目不得被解除 pin 拉入 LRU"
    );
    cache.retain_transient(None);
    assert_eq!(cache.order.front(), Some(&fading), "解除暂留后回 LRU 队首");
}

#[test]
fn reader_cache_100mb_never_evicts_left_library_clip_cover() {
    let mb = 1024 * 1024;
    // 左侧列表使用的 library.image_cache 与阅读器独立分池（同一套生产预算规则）。
    let mut library = super::BudgetedImageCache::with_limits(
        super::IMAGE_BUDGET_BYTES,
        super::IMAGE_ENTRY_CAP,
    );
    let mut reader = super::BudgetedImageCache::with_limits(
        super::READER_IMAGE_BUDGET_BYTES,
        super::READER_IMAGE_ENTRY_CAP,
    );
    assert_eq!(
        super::READER_IMAGE_BUDGET_BYTES,
        if cfg!(target_family = "wasm") { 48 * mb } else { 64 * mb }
    );
    assert_eq!(
        super::READER_IMAGE_ENTRY_CAP,
        if cfg!(target_family = "wasm") { 80 } else { 200 }
    );

    let clip_cover = library.insert_fake("/clips/left-cover-512.jpg", 2 * mb);
    // 阅读器正文/小红书图集连续写入 100 MB 多图，触发自身多次 LRU 淘汰。
    for i in 0..10 {
        reader.insert_fake(&format!("/reader/body-{i}.jpg"), 10 * mb);
        assert!(
            library.contains(&clip_cover),
            "阅读器第 {i} 张图不得影响左侧剪藏封面缓存"
        );
        assert_eq!(library.bytes, 2 * mb);
    }
    assert!(reader.bytes <= super::READER_IMAGE_BUDGET_BYTES);
    assert!(reader.bytes > 0);
    assert!(!reader.contains(&clip_cover), "阅读器与图库缓存实例互相独立");
}
