//! iCloud 照片时间线纯模型缓存、虚拟布局与 11470 项合成样本指标回归。

use std::collections::HashSet;
use std::rc::Rc;
use std::time::Instant;

use fullfold_core::quiet_gallery::QuietImage;

use super::super::layout::*;
use super::super::model::*;
use super::*;

const BASE_MS: i64 = 1_797_465_600_000; // 2026-12-17T12:00:00Z

fn photo(index: usize) -> QuietImage {
    let (width, height) = match index % 9 {
        0 => (4032, 3024),
        1 => (3024, 4032),
        2 => (3000, 3000),
        3 => (1920, 1080),
        4 => (1080, 1920),
        5 => (3000, 2000),
        6 => (2000, 3000),
        7 => (4000, 3000),
        _ => (1600, 1200),
    };
    // 900 个自然日循环（覆盖 2024–2026 三个年份），每日约 12 张 11470 样本。
    let day = (index as i64) % 900;
    let mtime = BASE_MS - day * 86_400_000 + ((index / 900) as i64 % 12) * 37_000;
    QuietImage {
        rel: format!("apple-photo/{index:05}"),
        name: format!("IMG_{index:05}.HEIC"),
        mtime,
        width,
        height,
        is_video: index % 29 == 0,
        is_screenshot: index % 23 == 0,
        favorite: index % 11 == 0,
        source_id: format!("L/{index:05}"),
        ..Default::default()
    }
}

fn synthetic(count: usize) -> Vec<QuietImage> {
    (0..count).map(photo).collect()
}

fn params(mode: AppleDateMode, layout_mode: AppleLayoutMode) -> AppleLayoutParams {
    AppleLayoutParams {
        mode,
        layout_mode,
        content_w: 1200.0,
        avail_w: 1160.0,
        target_h: 168.0,
        tile_scale: 215.0,
        gap: 7.0,
    }
}

fn filter_key(flat: &Rc<Vec<QuietImage>>) -> AppleTimelineFilterKey {
    AppleTimelineFilterKey {
        flat_ptr: Rc::as_ptr(flat) as *const () as usize,
        flat_len: flat.len(),
        view_favorites: false,
        date_mode: AppleDateMode::Day,
        scope_year: None,
        scope_month: None,
        date_from: None,
        date_to: None,
        media_filter: AppleMediaFilter::All,
        hide_screenshots: false,
        recently_added_only: false,
        imported_only: false,
        selected_album_id: None,
        albums_revision: 0,
        imported_revision: 0,
    }
}

fn assert_layout_geometry(layout: &AppleTimelineLayout) {
    let mut prev_top = -1.0f32;
    let mut sum = 0.0f32;
    assert_eq!(layout.sizes.len(), layout.rows.len());
    for row in &layout.rows {
        assert!(row.h.is_finite() && row.h > 0.0, "row h must be positive");
        assert!(row.top >= prev_top, "row tops must be monotonic");
        assert!((row.top - sum).abs() < 0.05, "row.top prefix must match sum");
        prev_top = row.top;
        sum += row.h;
    }
    assert!(layout.total_h > 0.0 && layout.total_h.is_finite());
    assert!((layout.total_h - sum).abs() < 0.05);
}

fn visible_and_prefetch_bounded(
    layout: &AppleTimelineLayout,
    scroll_top: f32,
    viewport_h: f32,
) -> (Vec<AppleVisibleHit>, Vec<AppleVisibleHit>) {
    let visible = layout.visible_hits(scroll_top, viewport_h);
    let mut seen = HashSet::new();
    for hit in &visible {
        assert!(seen.insert(hit.flat_ix), "visible hits must not duplicate cards");
        assert_eq!(hit.px, APPLE_CARD_THUMB_PX);
        assert!(
            hit.y < scroll_top + viewport_h && hit.y + hit.h > scroll_top,
            "visible hit must intersect viewport: hit={hit:?} scroll={scroll_top}"
        );
    }
    for dir in [1i8, -1] {
        let prefetch = layout.prefetch_hits(scroll_top, viewport_h, dir, 999);
        assert!(prefetch.len() <= APPLE_PREFETCH_MAX_CARDS);
        let mut pseen = HashSet::new();
        for hit in &prefetch {
            assert!(pseen.insert(hit.flat_ix), "prefetch must not duplicate cards");
            if dir >= 0 {
                assert!(
                    hit.y + hit.h > scroll_top + viewport_h,
                    "forward prefetch must be beyond viewport bottom"
                );
                assert!(hit.y < scroll_top + viewport_h + APPLE_PREFETCH_MAX_H + 1.0);
            } else {
                assert!(hit.y < scroll_top, "backward prefetch must be above viewport top");
                assert!(
                    hit.y + hit.h
                        > scroll_top - viewport_h.clamp(120.0, APPLE_PREFETCH_MAX_H) - 1.0
                );
            }
        }
    }
    let capped = layout.prefetch_hits(scroll_top, viewport_h, 1, 5);
    assert!(capped.len() <= 5);
    (visible, layout.prefetch_hits(scroll_top, viewport_h, 1, APPLE_PREFETCH_MAX_CARDS))
}

#[test]
fn synthetic_11470_groups_and_layouts_are_cached_and_bounded() {
    let flat = Rc::new(synthetic(11_470));
    let mut store = AppleTimelineStore::default();
    let mut key = filter_key(&flat);
    let imported = HashSet::new();

    let groups = store.ensure_groups(&flat, key.clone(), None, None, &imported);
    assert_eq!(store.group_builds, 1, "同屏多次渲染只分组一次");
    assert_eq!(store.total_matching(), 11_470);
    assert_eq!(store.latest_year(), Some(2026));
    let total_in_groups: usize = groups.iter().map(|g| g.indices.len()).sum();
    assert_eq!(total_in_groups, 11_470);
    assert!(groups.len() > 500, "按日分组应保留真实日期粒度");
    let year_months = store.year_months();
    assert_eq!(year_months.iter().map(|(_, _, n)| *n).sum::<usize>(), 11_470);
    assert!(year_months.windows(2).all(|w| (w[0].0, w[0].1) > (w[1].0, w[1].1)));

    // 同帧 60 次读取只复用缓存（不重新分组）。
    for _ in 0..60 {
        let again = store.ensure_groups(&flat, key.clone(), None, None, &imported);
        assert_eq!(again.len(), groups.len());
    }
    assert_eq!(store.group_builds, 1);

    let mut total_layouts = 0u64;
    let mut first_screen_max = 0usize;
    for mode in AppleDateMode::ALL {
        key.date_mode = mode;
        let before_groups = store.group_builds;
        let groups = store.ensure_groups(&flat, key.clone(), None, None, &imported);
        assert_eq!(store.group_builds, before_groups + 1, "模式变化只重建一次分组");
        assert_eq!(
            store.ensure_groups(&flat, key.clone(), None, None, &imported).len(),
            groups.len()
        );
        assert_eq!(store.group_builds, before_groups + 1);
        for lm in AppleLayoutMode::ALL {
            let p = params(mode, lm);
            let before_layouts = store.layout_builds;
            let layout = store.ensure_layout(flat.as_slice(), &p);
            assert_eq!(store.layout_builds, before_layouts + 1);
            total_layouts += 1;
            assert_eq!(
                store.ensure_layout(flat.as_slice(), &p).rows.len(),
                layout.rows.len()
            );
            assert_eq!(store.layout_builds, before_layouts + 1);
            assert_layout_geometry(&layout);
            let expected_cards = match mode {
                AppleDateMode::Year | AppleDateMode::Month => groups.len(),
                AppleDateMode::Day | AppleDateMode::Continuous => 11_470,
            };
            assert_eq!(layout.card_count, expected_cards, "mode={mode:?} lm={lm:?}");

            let (visible, prefetch) = visible_and_prefetch_bounded(&layout, 0.0, 900.0);
            assert!(!visible.is_empty(), "首屏应命中真实可见卡片");
            assert!(visible.len() <= 120, "首屏只渲染视口附近: {}", visible.len());
            assert!(visible.len() < 11_470);
            assert!(prefetch.len() <= APPLE_PREFETCH_MAX_CARDS);
            first_screen_max = first_screen_max.max(visible.len());

            let max_scroll = (layout.total_h - 900.0).max(0.0);
            for frac in [0.1f32, 0.35, 0.7, 0.95, 1.0] {
                let top = max_scroll * frac;
                let (hits, _) = visible_and_prefetch_bounded(&layout, top, 900.0);
                assert!(!hits.is_empty(), "滚动位置应有可见命中 top={top} mode={mode:?} lm={lm:?}");
                assert!(hits.len() <= 200);
            }
            let emptied = layout.visible_hits(max_scroll + layout.total_h, 900.0);
            assert!(emptied.is_empty(), "远滚出内容后无可见卡片");
        }
    }
    assert_eq!(store.group_builds, 5, "默认 + 4 模式各一次");
    assert_eq!(store.layout_builds, total_layouts);
    assert!(first_screen_max <= 120, "max first screen {first_screen_max}");

    // 切回已缓存键：同一 store 只改回原 key 也会重建（单槽缓存，但键变才重建一次）。
    key.date_mode = AppleDateMode::Day;
    let before = store.group_builds;
    store.ensure_groups(&flat, key.clone(), None, None, &imported);
    assert_eq!(store.group_builds, before + 1);
    assert!(store.ensure_layout(flat.as_slice(), &params(AppleDateMode::Day, AppleLayoutMode::Justified)).card_count == 11_470);
}

#[test]
fn store_invalidates_on_filters_albums_imported_and_new_dataset() {
    let flat = Rc::new(synthetic(600));
    let total = flat.len();
    let mut store = AppleTimelineStore::default();
    let imported: HashSet<String> = ["L/00001".to_string()].into_iter().collect();
    let album: Vec<String> = ["L/00002", "L/00003"].iter().map(|s| s.to_string()).collect();
    let recent: Vec<String> = ["L/00004"].iter().map(|s| s.to_string()).collect();

    let mut key = filter_key(&flat);
    store.ensure_groups(&flat, key.clone(), None, None, &imported);
    assert_eq!(store.group_builds, 1);
    let base_matching = store.total_matching();

    let mut assert_rebuild = |store: &mut AppleTimelineStore, k: AppleTimelineFilterKey, album_ids: Option<&[String]>, recent_ids: Option<&[String]>, label: &str| {
        let before = store.group_builds;
        let groups = store.ensure_groups(&flat, k.clone(), album_ids, recent_ids, &imported);
        assert_eq!(store.group_builds, before + 1, "筛选变化应重建一次: {label}");
        assert!(groups.iter().all(|g| !g.indices.is_empty()));
        let repeated = store.ensure_groups(&flat, k, album_ids, recent_ids, &imported);
        assert_eq!(store.group_builds, before + 1, "相同筛选不得重复分组: {label}");
        assert_eq!(repeated.len(), groups.len());
    };

    // 收藏视图由调用方先按视图生成 flat；新 flat + view_favorites 键都必须失效旧缓存。
    let fav_flat = Rc::new(
        flat.iter()
            .filter(|img| img.favorite)
            .cloned()
            .collect::<Vec<_>>(),
    );
    assert!(fav_flat.len() > 0 && fav_flat.len() < total);
    let mut fav_key = filter_key(&fav_flat);
    fav_key.view_favorites = true;
    let before = store.group_builds;
    store.ensure_groups(&fav_flat, fav_key.clone(), None, None, &imported);
    assert_eq!(store.group_builds, before + 1);
    assert_eq!(store.total_matching(), fav_flat.len());
    assert_eq!(store.ensure_groups(&fav_flat, fav_key, None, None, &imported).len(), store.groups().len());
    assert_eq!(store.group_builds, before + 1);

    key.view_favorites = false;
    key.scope_year = Some(2026);
    let k2026 = key.clone();
    let before = store.group_builds;
    let g2026 = store.ensure_groups(&flat, k2026.clone(), None, None, &imported);
    assert_eq!(store.group_builds, before + 1);
    let sum2026: usize = g2026.iter().map(|g| g.indices.len()).sum();
    assert!(sum2026 > 0 && sum2026 < base_matching);

    key = k2026.clone();
    key.scope_month = Some((2026, 12));
    assert_rebuild(&mut store, key.clone(), None, None, "scope month");

    key = k2026.clone();
    key.date_from = Some((2026, 1, 1));
    key.date_to = Some((2026, 1, 31));
    let before = store.group_builds;
    store.ensure_groups(&flat, key.clone(), None, None, &imported);
    assert_eq!(store.group_builds, before + 1);
    assert!(store.total_matching() > 0 && store.total_matching() < base_matching);

    let mut extra = filter_key(&flat);
    extra.media_filter = AppleMediaFilter::Videos;
    assert_rebuild(&mut store, extra.clone(), None, None, "videos");
    assert!(store.total_matching() > 0 && store.total_matching() < total);

    extra.media_filter = AppleMediaFilter::All;
    extra.hide_screenshots = true;
    let before = store.group_builds;
    store.ensure_groups(&flat, extra.clone(), None, None, &imported);
    assert_eq!(store.group_builds, before + 1);
    assert!(store.total_matching() < total);

    extra.hide_screenshots = false;
    extra.imported_only = true;
    let before = store.group_builds;
    store.ensure_groups(&flat, extra.clone(), None, None, &imported);
    assert_eq!(store.group_builds, before + 1);
    assert_eq!(store.total_matching(), 1);
    assert_eq!(store.groups()[0].indices, vec![1]);

    extra.imported_only = false;
    extra.recently_added_only = true;
    let before = store.group_builds;
    store.ensure_groups(&flat, extra.clone(), None, Some(&recent), &imported);
    assert_eq!(store.group_builds, before + 1);
    assert_eq!(store.total_matching(), 1);

    extra.recently_added_only = false;
    extra.selected_album_id = Some("ALB".into());
    let before = store.group_builds;
    store.ensure_groups(&flat, extra.clone(), Some(&album), None, &imported);
    assert_eq!(store.group_builds, before + 1);
    assert_eq!(store.total_matching(), 2);

    // 空白相簿（相簿集合版本推进、找不到所选 id 时回退空集）不显示全库照片。
    extra.albums_revision = 1;
    let no_ids: Vec<String> = Vec::new();
    let before = store.group_builds;
    store.ensure_groups(&flat, extra.clone(), Some(&no_ids), None, &imported);
    assert_eq!(store.group_builds, before + 1);
    assert_eq!(store.total_matching(), 0);

    // 相簿 / 已导入底层版本推进也失效分组缓存。
    extra.albums_revision = 2;
    assert_rebuild(&mut store, extra.clone(), None, None, "albums revision");
    extra.imported_revision = 1;
    assert_rebuild(&mut store, extra, None, None, "imported revision");

    // 数据集更新（新 Rc，即使长度相同）必须重建分组缓存。
    key = filter_key(&flat);
    store.ensure_groups(&flat, key.clone(), None, None, &imported);
    let new_flat = Rc::new(flat.as_slice().to_vec());
    let before = store.group_builds;
    store.ensure_groups(&new_flat, key.clone(), None, None, &imported);
    assert_eq!(store.group_builds, before + 1, "数据集换新 Rc 必须失效");

    // 布局键变化（宽度 / 缩略图大小 / 排列）只重建布局，不重建分组。
    let p = params(AppleDateMode::Day, AppleLayoutMode::Justified);
    store.ensure_layout(new_flat.as_slice(), &p);
    let layouts = store.layout_builds;
    let groups = store.group_builds;
    let mut p2 = p.clone();
    p2.avail_w += 120.0;
    store.ensure_layout(new_flat.as_slice(), &p2);
    assert_eq!(store.layout_builds, layouts + 1);
    assert_eq!(store.group_builds, groups);
    p2 = p.clone();
    p2.tile_scale = 260.0;
    store.ensure_layout(new_flat.as_slice(), &p2);
    assert_eq!(store.layout_builds, layouts + 2);
    p2 = p.clone();
    p2.layout_mode = AppleLayoutMode::Masonry;
    store.ensure_layout(new_flat.as_slice(), &p2);
    assert_eq!(store.layout_builds, layouts + 3);
    assert_eq!(store.ensure_layout(new_flat.as_slice(), &p).rows.len(), store.ensure_layout(new_flat.as_slice(), &p).rows.len());
}

#[test]
fn layout_anchor_restores_same_card_across_layout_changes() {
    let flat = synthetic(900);
    let p = params(AppleDateMode::Day, AppleLayoutMode::Justified);
    let layout = build_apple_timeline_layout(
        &group_apple_indices(&flat, AppleDateMode::Day, None, None),
        &flat,
        &p,
    );
    let viewport = 900.0f32;
    let scroll = ((layout.total_h - viewport) * 0.4).max(0.0);
    let anchor = layout.anchor(scroll, viewport).expect("mid scroll should hit a card");
    let slot = layout.slot_for(anchor.flat_ix).expect("anchor has slot");
    assert!((slot.y - scroll - anchor.offset_in_viewport).abs() < 0.05);

    for (mode, lm) in [
        (AppleDateMode::Day, AppleLayoutMode::Masonry),
        (AppleDateMode::Day, AppleLayoutMode::Square),
        (AppleDateMode::Day, AppleLayoutMode::Justified),
    ] {
        let p2 = params(mode, lm);
        let rebuilt = build_apple_timeline_layout(
            &group_apple_indices(&flat, mode, None, None),
            &flat,
            &p2,
        );
        let restored = rebuilt
            .scroll_top_for_anchor(&anchor)
            .expect("same cards should keep anchor");
        let new_slot = rebuilt.slot_for(anchor.flat_ix).expect("anchor card slot");
        assert!(
            (new_slot.y - restored - anchor.offset_in_viewport).abs() < 0.05,
            "anchor offset must survive layout change mode={mode:?} lm={lm:?}"
        );
        let hits = rebuilt.visible_hits(restored, viewport);
        assert!(hits.iter().any(|h| h.flat_ix == anchor.flat_ix), "anchor card must be visible after rebuild");
        assert!(restored >= 0.0);
    }

    // 年/月封面模式没有逐卡槽位：分组首张封面可定位同一日期。
    let month_layout = build_apple_timeline_layout(
        &group_apple_indices(&flat, AppleDateMode::Month, None, None),
        &flat,
        &params(AppleDateMode::Month, AppleLayoutMode::Justified),
    );
    let month_groups = group_apple_indices(&flat, AppleDateMode::Month, None, None);
    let group = month_groups
        .iter()
        .find(|g| g.indices.binary_search(&anchor.flat_ix).is_ok())
        .expect("anchor belongs to a month");
    let cover = group.indices[0];
    let cover_scroll = month_layout
        .scroll_top_for_anchor(&AppleScrollAnchor {
            flat_ix: cover,
            offset_in_viewport: 0.0,
        })
        .expect("cover slot exists");
    assert!(month_layout.slot_for(anchor.flat_ix).is_none());
    let cover_hits = month_layout.visible_hits(cover_scroll, viewport);
    assert!(cover_hits.iter().any(|h| h.flat_ix == cover));
}

#[test]
fn filters_apply_together_and_match_compat_old_grouping_without_extra_filters() {
    let flat = synthetic(240);
    let imported: HashSet<String> = flat
        .iter()
        .filter(|img| img.source_id.ends_with('0'))
        .map(|img| img.source_id.clone())
        .collect();
    let album: Vec<String> = flat.iter().take(60).map(|img| img.source_id.clone()).collect();
    let recent: Vec<String> = flat.iter().skip(10).take(50).map(|img| img.source_id.clone()).collect();

    for mode in AppleDateMode::ALL {
        let (groups, latest, total) = group_apple_indices_filtered(
            &flat, mode, None, None, None, None, AppleMediaFilter::All, false, None, None, false, &imported,
        );
        let legacy = group_apple_indices_in_range(&flat, mode, None, None, None, None);
        assert_eq!(groups, legacy, "无额外筛选时应与旧分组保持同序同结果 mode={mode:?}");
        assert_eq!(total, flat.len());
        assert_eq!(latest, Some(2026));
    }

    let (groups, _, total) = group_apple_indices_filtered(
        &flat,
        AppleDateMode::Day,
        Some(2026),
        None,
        Some((2026, 1, 1)),
        Some((2026, 12, 31)),
        AppleMediaFilter::Videos,
        true,
        Some(&album),
        Some(&recent),
        true,
        &imported,
    );
    let mut count = 0usize;
    for g in &groups {
        for &ix in &g.indices {
            let img = &flat[ix];
            assert!(img.is_video);
            assert!(!img.is_screenshot);
            assert!(imported.contains(&img.source_id));
            assert!(album.contains(&img.source_id));
            assert!(recent.contains(&img.source_id));
            let (y, m, _) = utc_ymd_from_ms(img.mtime).unwrap();
            assert_eq!(y, 2026);
            assert!((1..=12).contains(&m));
            count += 1;
        }
    }
    assert_eq!(count, total);
}

#[test]
fn synthetic_11470_before_after_metrics_are_bounded_and_recorded() {
    let flat = synthetic(11_470);
    let total = flat.len();

    // 旧路径（基线同一函数）：每次渲染都全量分组；渲染上限 400 张卡片。
    let old_frames = 30usize;
    let t_old = Instant::now();
    let mut old_groups = Vec::new();
    for _ in 0..old_frames {
        old_groups = group_apple_indices_in_range(&flat, AppleDateMode::Day, None, None, None, None);
    }
    let old_group_ms = t_old.elapsed().as_secs_f64() * 1000.0;
    let old_render_order: Vec<usize> = old_groups
        .iter()
        .flat_map(|g| g.indices.iter().copied())
        .take(APPLE_TIMELINE_PAGE_SIZE)
        .collect();
    let old_first_screen_cards = old_render_order.len();
    // 旧队列以 push_front 接入可见请求：在途 8 张之后按渲染逆序派发（队首是最后渲染的一张）。
    let old_first_queued_flat_ix = old_render_order.last().copied().unwrap_or(0);
    let old_reverse_window = {
        let mut q = std::collections::VecDeque::new();
        for ix in old_render_order
            .iter()
            .skip(crate::ui::quiet_gallery_view::QUIET_THUMB_INFLIGHT)
        {
            q.push_front(*ix);
        }
        (q.len(), q.front().copied(), q.back().copied())
    };

    // 新路径：同一 11470 项合成样本，四模式三排列共用缓存。
    let rc_flat = Rc::new(flat.clone());
    let mut store = AppleTimelineStore::default();
    let key = filter_key(&rc_flat);
    let imported = HashSet::new();
    let t_new_groups = Instant::now();
    store.ensure_groups(&rc_flat, key.clone(), None, None, &imported);
    for _ in 0..old_frames {
        store.ensure_groups(&rc_flat, key.clone(), None, None, &imported);
    }
    let new_group_ms = t_new_groups.elapsed().as_secs_f64() * 1000.0;
    let p_day = params(AppleDateMode::Day, AppleLayoutMode::Justified);
    let layout = store.ensure_layout(rc_flat.as_slice(), &p_day);
    let t_new_frames = Instant::now();
    for _ in 0..old_frames {
        let _ = store.ensure_groups(&rc_flat, key.clone(), None, None, &imported);
        let _ = store.ensure_layout(rc_flat.as_slice(), &p_day);
    }
    let new_frame_ms = t_new_frames.elapsed().as_secs_f64() * 1000.0;
    let visible = layout.visible_hits(0.0, 900.0);
    let prefetch = layout.prefetch_hits(0.0, 900.0, 1, APPLE_PREFETCH_MAX_CARDS);
    // 新首屏请求顺序：先用 8 个普通占位任务占满后台槽位，避免测试触发真实 PhotoKit；
    // 全量可见按渲染顺序进入可见段（FIFO），预取排在可见段之后。
    let bg = crate::bg::Bg::start();
    let mut queue = crate::ui::quiet_gallery_view::QuietThumbCache::new();
    for i in 0..crate::ui::quiet_gallery_view::QUIET_THUMB_INFLIGHT {
        queue.request(
            &(std::path::PathBuf::from(format!("/tmp/fullfold-busy-{i}.png")), 512),
            i,
            &bg,
            crate::ui::quiet_gallery_view::QuietThumbPriority::Visible,
        );
    }
    for hit in &visible {
        let source = rc_flat[hit.flat_ix].thumb_source(std::path::Path::new("/"));
        queue.request(
            &(source, hit.px),
            hit.flat_ix,
            &bg,
            crate::ui::quiet_gallery_view::QuietThumbPriority::Visible,
        );
    }
    for hit in &prefetch {
        let source = rc_flat[hit.flat_ix].thumb_source(std::path::Path::new("/"));
        queue.request(
            &(source, hit.px),
            hit.flat_ix,
            &bg,
            crate::ui::quiet_gallery_view::QuietThumbPriority::Prefetch,
        );
    }
    let new_queue_order = queue.queued_flat_ixs();
    assert_eq!(
        new_queue_order,
        visible
            .iter()
            .map(|h| h.flat_ix)
            .chain(prefetch.iter().map(|h| h.flat_ix))
            .collect::<Vec<_>>(),
        "可见请求按渲染顺序 FIFO，预取排在其后"
    );
    let auto_cards = crate::state::apple_auto::apple_visible_cards_for_timeline(
        rc_flat.as_slice(),
        &layout,
        0.0,
        900.0,
    );

    // 滚动 20 个位置：新路径不重建分组 / 布局，可见与预取始终有界。
    let max_scroll = (layout.total_h - 900.0).max(0.0);
    let mut max_visible = 0usize;
    let mut max_prefetch = 0usize;
    let t_scroll = Instant::now();
    for step in 0..20 {
        let top = max_scroll * step as f32 / 19.0;
        let (hits, pre) = visible_and_prefetch_bounded(&layout, top, 900.0);
        max_visible = max_visible.max(hits.len());
        max_prefetch = max_prefetch.max(pre.len());
        let _ = store.ensure_groups(&rc_flat, key.clone(), None, None, &imported);
        let _ = store.ensure_layout(rc_flat.as_slice(), &p_day);
    }
    let scroll_ms = t_scroll.elapsed().as_secs_f64() * 1000.0;

    // 数据 saver 切换：关闭后按真实时间线视口立即观察并最多派发 2 个自动请求；开启即取消。
    use crate::state::apple_auto::{AppleAutoKey, AppleAutoScreen, AppleAutoState};
    let screen = AppleAutoScreen {
        layout_key: (0, layout.rows.len(), store.layout_builds, layout.avail_w.to_bits()),
        scroll_top_bits: 0f32.to_bits(),
        viewport_h_bits: 900f32.to_bits(),
        cards: auto_cards.clone(),
    };
    let mut auto = AppleAutoState::default();
    let immediate = auto.force_observe(Some(screen.clone()), true, true);
    let mut enqueued = 0usize;
    for card in &auto_cards {
        if auto.enqueue(&AppleAutoKey::new(card.local_id.clone(), card.px)) {
            enqueued += 1;
        }
    }
    let dispatched = auto.take_dispatch();
    assert!(immediate && auto.screen_stable);
    assert_eq!(dispatched.len(), 2, "自动补图全局最多 2 个在途");
    auto.observe(None, false, true); // 开启省流量：立即取消并清空自动屏幕
    let cancelled = dispatched
        .iter()
        .filter(|d| d.cancel.load(std::sync::atomic::Ordering::Relaxed))
        .count();
    assert_eq!(cancelled, 2);
    assert!(auto.in_flight.is_empty() && auto.queue.is_empty());

    assert_eq!(store.group_builds, 1, "11470 项首屏 + 滚动 20 次只分组 1 次");
    assert_eq!(store.layout_builds, 1, "同参数只布局 1 次");
    assert!(visible.len() <= 120);
    assert!(prefetch.len() <= APPLE_PREFETCH_MAX_CARDS);
    assert!(auto_cards.len() <= visible.len());
    assert!(auto_cards.iter().all(|c| !rc_flat[c.flat_ix].is_video));
    assert!(old_groups.len() > 100);
    println!(
        "METRICS synthetic_n={total} old_group_calls={old_frames} old_group_cost_ms={old_group_ms:.2} new_group_builds={} new_group_cost_ms={new_group_ms:.3} new_30_frames_cost_ms={new_frame_ms:.3} old_first_screen_cards={old_first_screen_cards} new_first_screen_visible={} new_first_screen_prefetch={} new_auto_cards={} old_queue_len={} old_queue_front_ix={:?} old_first_queued_flat_ix={old_first_queued_flat_ix} new_queue_len={} new_queue_first={:?} new_queue_last={:?} new_visible_first_flat_ix={:?} new_visible_last_flat_ix={:?} old_auto_observed_cards=0 max_visible_scroll={max_visible} max_prefetch_scroll={max_prefetch} scroll_20_frames_ms={scroll_ms:.3} auto_enqueued={enqueued} auto_dispatched={} data_saver_cancelled={cancelled}",
        store.group_builds,
        visible.len(),
        prefetch.len(),
        auto_cards.len(),
        old_reverse_window.0,
        old_reverse_window.1,
        new_queue_order.len(),
        new_queue_order.first(),
        new_queue_order.last(),
        visible.first().map(|h| h.flat_ix),
        visible.last().map(|h| h.flat_ix),
        dispatched.len(),
    );
}

#[test]
fn timeline_masonry_tall_image_crosses_bands_and_stays_visible_once_without_duplicates() {
    let mut images: Vec<QuietImage> = (0..16).map(photo).collect();
    // 极端长图（1:20）：卡片高度约 3880px，真实跨越 5 个 800px 瀑布流带。
    images[0].width = 100;
    images[0].height = 2000;
    images[0].is_video = false;
    for img in images.iter_mut() {
        img.mtime = BASE_MS; // 同一日期分组，确保在同一连续瀑布流里
    }
    let flat = Rc::new(images);
    let mut store = AppleTimelineStore::default();
    let key = filter_key(&flat);
    let imported = HashSet::new();
    store.ensure_groups(&flat, key.clone(), None, None, &imported);
    let p = AppleLayoutParams {
        mode: AppleDateMode::Day,
        layout_mode: AppleLayoutMode::Masonry,
        content_w: 1200.0,
        avail_w: 1160.0,
        target_h: 168.0,
        tile_scale: 215.0,
        gap: 7.0,
    };
    let layout = store.ensure_layout(flat.as_slice(), &p);
    let slot = layout.slot_for(0).expect("长图应有真实槽位");
    assert!(slot.h > crate::MASONRY_BAND * 2.0, "长图高度应跨多个带: {}", slot.h);

    // 深入长图下半部分（起点已在多个带之前）：可见命中仍必须包含长图且只出现一次。
    let scroll_top = slot.y + crate::MASONRY_BAND * 2.0 + 120.0;
    let hits = layout.visible_hits(scroll_top, 700.0);
    let tall: Vec<_> = hits.iter().filter(|h| h.flat_ix == 0).collect();
    assert_eq!(tall.len(), 1, "跨带长图只能命中一次: {hits:?}");
    assert_eq!(tall[0].y, slot.y);
    assert!(tall[0].h > crate::MASONRY_BAND * 2.0);
    assert!(
        scroll_top - tall[0].y > crate::MASONRY_BAND,
        "长图起点应远在当前首可见带之前"
    );
    let mut seen = HashSet::new();
    for hit in &hits {
        assert!(seen.insert(hit.flat_ix), "可见命中不得重复卡片 {hit:?}");
        assert!(hit.y < scroll_top + 700.0 && hit.y + hit.h > scroll_top);
    }
    let anchor = layout.anchor(scroll_top, 700.0).expect("应有首可见锚点");
    assert!(anchor.flat_ix == 0 || seen.contains(&anchor.flat_ix));
    let auto_cards = crate::state::apple_auto::apple_visible_cards_for_timeline(
        flat.as_slice(),
        &layout,
        scroll_top,
        700.0,
    );
    assert_eq!(
        auto_cards.iter().filter(|c| c.local_id == flat[0].source_id).count(),
        1,
        "自动补图屏也必须恰好包含一次跨带长图"
    );
    // 视口再下移到长图尾部仍在屏内：覆盖不同带归属切换时仍只有一次且不丢。
    let tail_top = slot.y + slot.h - 500.0;
    let tail_hits = layout.visible_hits(tail_top, 700.0);
    assert_eq!(
        tail_hits.iter().filter(|h| h.flat_ix == 0).count(),
        1,
        "长图尾部跨带归属切换时仍只命中一次"
    );
}
