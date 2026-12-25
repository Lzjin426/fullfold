//! 头栏/侧栏/相簿派生计数缓存与 11470 样本整条计算路径指标回归。

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Instant;

use fullfold_core::apple_photos::ApplePhotoAlbum;
use fullfold_core::quiet_gallery::{QuietDocGroup, QuietGallery, QuietImage};

use crate::bg::AppleFetchOutcome;
use crate::state::apple_auto::{
    AppleAutoObserve, AppleAutoScreen, AppleAutoState, apple_visible_cards_for_timeline,
    apple_auto_screen_layout_key,
};
use crate::state::apple_auto_flow::AppleAutoRuntime;
use crate::state::quiet::{ApplePhotosState, QuietState};
use crate::ui::quiet_gallery_view::apple_timeline::AppleTimelineFilterKey;
use crate::ui::quiet_gallery_view::{
    AppleDateMode, AppleLayoutMode, AppleLayoutParams, AppleMediaFilter, AppleTimelineStore,
    QuietGalleryPhase, QuietThumbCache,
};

const BASE_MS: i64 = 1_797_465_600_000;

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

fn quiet_state_for_derived() -> QuietState {
    QuietState {
        phase: QuietGalleryPhase::Hidden,
        root: None,
        pending: false,
        repos: Vec::new(),
        repo_counts: HashMap::new(),
        count_scans_inflight: HashMap::new(),
        loaded_repo: None,
        scan_generation: 0,
        flat: Rc::new(Vec::new()),
        flat_revision: 0,
        repo_picker: None,
        obsidian_picker: None,
        external_mount: None,
        offline_notice: None,
        scan_ms: 0,
        cache_used: false,
        scan_cancel: None,
        cancel_auto: false,
        scan_progress: None,
        owners: Rc::new(HashMap::new()),
        memory: HashMap::new(),
        pending_scroll_y: None,
        epoch: 0,
        layout_key: (0, 0, 0, 0),
        masonry: Rc::new(Vec::new()),
        bands: Rc::new(Vec::new()),
        rows: Rc::new(Vec::new()),
        sizes: Rc::new(Vec::new()),
        scroll: crate::VirtualListScrollHandle::new(),
        thumbs: QuietThumbCache::new(),
        selection: Vec::new(),
        anchor_rel: None,
        hovered: None,
        marquee: None,
        marquee_anchor: None,
        apple: ApplePhotosState::default(),
        external_tags: Default::default(),
        folder_filter: Default::default(),
        pending_reveal: None,
        eagle_folders: None,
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

#[test]
fn cached_header_sidebar_album_counts_and_synthetic_11470_full_path_metrics() {
    let n = 11_470usize;
    let images: Vec<QuietImage> = (0..n).map(photo).collect();
    let favorites: usize = images.iter().filter(|i| i.favorite).count();
    let mut state = quiet_state_for_derived();
    let rc_images = Rc::new(images.clone());
    let gallery = QuietGallery {
        groups: vec![QuietDocGroup {
            doc_rel: "apple.xml".into(),
            title: "iCloud".into(),
            folder: String::new(),
            images: images.clone(),
        }],
        uncategorized: Vec::new(),
        total_images: n,
        docs_total: 1,
    };
    state.flat = Rc::clone(&rc_images);
    state.phase = QuietGalleryPhase::Ready(Rc::new(gallery));
    state.apple.active = true;
    state.apple.imported_loaded = true;
    state.apple.imported_revision = 1;
    state.apple.imported_ids = (0..600)
        .map(|i| if i < 500 { format!("L/{i:05}") } else { format!("MISSING/{i}") })
        .collect();
    state.apple.albums_loaded = true;
    state.apple.albums_revision = 1;
    state.apple.albums = (0..12)
        .map(|a| ApplePhotoAlbum {
            id: format!("ALB/{a}"),
            title: format!("Album {a}"),
            asset_ids: (0..400)
                .map(|i| format!("L/{:05}", (a * 311 + i * 7) % n))
                .collect(),
        })
        .collect();

    // 头栏：全部/收藏计数只遍历一次，之后 30 帧 O(1) 读取。
    let t_header = Instant::now();
    for _ in 0..30 {
        assert_eq!(state.apple_view_counts(), (n, favorites));
    }
    let header_30_ms = t_header.elapsed().as_secs_f64() * 1000.0;

    // 侧栏「已导入」：只构建一次可见集合、只求交一次，之后 30 帧 O(1)。
    let t_imported = Instant::now();
    for _ in 0..30 {
        assert_eq!(state.apple_imported_visible_count(), Some(500));
    }
    let imported_30_ms = t_imported.elapsed().as_secs_f64() * 1000.0;

    // 侧栏与相簿菜单共用同一次相簿交集结果（Rc 指针复用，不克隆 album.asset_ids）。
    let t_albums = Instant::now();
    let first_rows = state.apple_album_rows();
    for _ in 0..30 {
        let again = state.apple_album_rows();
        assert!(Rc::ptr_eq(&first_rows, &again), "相簿计数结果应按帧复用同一 Rc");
    }
    let albums_30_ms = t_albums.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(first_rows.len(), 12);
    assert!(first_rows.iter().all(|r| r.count > 0 && r.count <= 400));
    let derived = &state.apple.derived;
    assert_eq!(derived.view_builds, 1, "30 帧头栏计数只遍历全集一次");
    assert_eq!(derived.visible_builds, 1, "可见 source_id 集合只建一次");
    assert_eq!(derived.imported_builds, 1, "30 帧侧栏已导入只求交一次");
    assert_eq!(derived.album_builds, 1, "30 帧侧栏/菜单相簿只求交一次");
    let steady_builds = (derived.view_builds, derived.visible_builds, derived.imported_builds, derived.album_builds);

    // 缓存失效：相簿版本推进 / 导入版本推进 / 清单换新才重算一次。
    state.apple.albums_revision = 2;
    let _ = state.apple_album_rows();
    assert_eq!(state.apple.derived.album_builds, 2);
    state.apple.imported_revision = 2;
    let _ = state.apple_imported_visible_count();
    assert_eq!(state.apple.derived.imported_builds, 2);
    state.flat = Rc::new(images.clone());
    let _ = state.apple_album_rows();
    let _ = state.apple_imported_visible_count();
    assert_eq!(state.apple.derived.visible_builds, 2);
    // 还原最快路径用于整条路径计时。
    state.flat = Rc::clone(&rc_images);
    state.apple.albums_revision = 1;
    state.apple.imported_revision = 1;
    let _ = state.apple_album_rows();
    let _ = state.apple_imported_visible_count();

    // 时间线整条计算路径：分组一次、布局一次；30 帧重复读取缓存 + 可见/预取/锚点 + 自动屏幕。
    let mut store = AppleTimelineStore::default();
    let key = filter_key(&rc_images);
    let imported_empty = HashSet::new();
    store.ensure_groups(&rc_images, key.clone(), None, None, &imported_empty);
    let params = AppleLayoutParams {
        mode: AppleDateMode::Day,
        layout_mode: AppleLayoutMode::Justified,
        content_w: 1200.0,
        avail_w: 1160.0,
        target_h: 168.0,
        tile_scale: 215.0,
        gap: 7.0,
    };
    let layout = store.ensure_layout(rc_images.as_slice(), &params);
    let visible = layout.visible_hits(0.0, 900.0);
    let prefetch = layout.prefetch_hits(0.0, 900.0, 1, 48);
    assert!(!visible.is_empty() && visible.len() <= 120);
    assert!(prefetch.len() <= 48);
    let t_timeline = Instant::now();
    for _ in 0..30 {
        let groups = store.ensure_groups(&rc_images, key.clone(), None, None, &imported_empty);
        assert!(!groups.is_empty());
        let p = params.clone();
        let lay = store.ensure_layout(rc_images.as_slice(), &p);
        let v = lay.visible_hits(0.0, 900.0);
        let pf = lay.prefetch_hits(0.0, 900.0, 1, 48);
        let _ = lay.anchor(0.0, 900.0);
        let _ = apple_visible_cards_for_timeline(rc_images.as_slice(), &lay, 0.0, 900.0);
        let _ = (v.len(), pf.len());
    }
    let timeline_30_ms = t_timeline.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(store.group_builds, 1);
    assert_eq!(store.layout_builds, 1);

    // 用真实流程与替身回包：关闭省流量 → 观察/停稳 → 派发（最多 2 个）→ 成功落地。
    let cards = apple_visible_cards_for_timeline(rc_images.as_slice(), &layout, 0.0, 900.0);
    let screen = AppleAutoScreen {
        layout_key: apple_auto_screen_layout_key(&layout, store.layout_builds, 0, AppleLayoutMode::Justified),
        scroll_top_bits: 0f32.to_bits(),
        viewport_h_bits: 900f32.to_bits(),
        cards: cards.clone(),
    };
    let cache = tempfile::tempdir().unwrap();
    let mut thumbs = QuietThumbCache::new();
    thumbs.set_cache_root(cache.path().to_path_buf());
    for card in &cards {
        let source = rc_images[card.flat_ix].thumb_source(std::path::Path::new("/"));
        thumbs.mark_cloud((source, card.px));
    }
    let mut previews = HashMap::new();
    let mut auto = AppleAutoState::default();
    let mut jobs = Vec::new();
    let generation_before = auto.next_generation;
    {
        let mut rt = AppleAutoRuntime {
            now_ms: 10_000,
            enabled: true,
            allowed: true,
            cache_root: Some(cache.path()),
            root: std::path::Path::new("/"),
            flat: rc_images.as_slice(),
            thumbs: &mut thumbs,
            previews: &mut previews,
            auto: &mut auto,
        };
        let outcome = rt.apply_data_saver_switch(false, Some(screen.clone()));
        assert_eq!(outcome.jobs.len(), 2, "真实流程严格最多 2 个在途");
        jobs.extend(outcome.jobs);
        assert_eq!(rt.observe(Some(screen.clone())), AppleAutoObserve::Stable);
    }
    let switch_jobs = jobs.len();
    assert!(generation_before < auto.next_generation);
    let first = jobs[0].clone();
    let out = {
        let mut rt = AppleAutoRuntime {
            now_ms: 10_000,
            enabled: true,
            allowed: true,
            cache_root: Some(cache.path()),
            root: std::path::Path::new("/"),
            flat: rc_images.as_slice(),
            thumbs: &mut thumbs,
            previews: &mut previews,
            auto: &mut auto,
        };
        rt.apply_result(
            first.local_id.clone(),
            first.px,
            first.generation,
            AppleFetchOutcome::ReadyBytes({
                let img = image::RgbImage::from_pixel(24, 16, image::Rgb([200, 50, 70]));
                let mut out = Vec::new();
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
                    .encode_image(&img)
                    .unwrap();
                out
            }),
            Some(&screen),
        )
    };
    assert!(out.applied.is_some());

    // 大视口可见超过 96：新可见项进入公平后备队列，不被旧上限直接丢弃。
    let bg = crate::bg::Bg::start();
    let mut queue = QuietThumbCache::new();
    for i in 0..crate::ui::quiet_gallery_view::QUIET_THUMB_INFLIGHT {
        queue.request(
            &(std::path::PathBuf::from(format!("/tmp/fullfold-metrics-busy-{i}.png")), 512),
            i,
            &bg,
            crate::ui::quiet_gallery_view::QuietThumbPriority::Visible,
        );
    }
    for ix in 100..250 {
        let source = rc_images[ix].thumb_source(std::path::Path::new("/"));
        queue.request(
            &(source, 512),
            ix,
            &bg,
            crate::ui::quiet_gallery_view::QuietThumbPriority::Visible,
        );
    }
    assert_eq!(queue.backlog_len(), 54);
    assert_eq!(queue.backlog_flat_ixs().first(), Some(&196));

    let first_image = rc_images
        .iter()
        .find(|image| image.source_id == first.local_id)
        .expect("派发资产应在清单中");
    let displayed = thumbs.get(&(first_image.thumb_source(std::path::Path::new("/")), first.px));
    assert!(displayed.as_ref().is_some_and(|path| path.is_file()), "自动回包应通过真实缓存路径可显示");
    println!(
        "METRICS2 synthetic_n={n} header_view_ms={header_30_ms:.4} imported_count_ms={imported_30_ms:.4} album_count_ms={albums_30_ms:.4} steady_view_builds={} steady_visible_builds={} steady_imported_builds={} steady_album_builds={} final_view_builds={} final_visible_builds={} final_imported_builds={} final_album_builds={} albums_rows={} groups={} group_builds={} layout_builds={} timeline_30_frames_ms={timeline_30_ms:.4} visible={} prefetch={} auto_cards={} flow_switch_jobs={switch_jobs} flow_applied={} flow_display_path={} backlog_after_150_visible={} backlog_first={:?}",
        steady_builds.0,
        steady_builds.1,
        steady_builds.2,
        steady_builds.3,
        state.apple.derived.view_builds,
        state.apple.derived.visible_builds,
        state.apple.derived.imported_builds,
        state.apple.derived.album_builds,
        first_rows.len(),
        store.groups().len(),
        store.group_builds,
        store.layout_builds,
        visible.len(),
        prefetch.len(),
        cards.len(),
        out.applied.is_some(),
        displayed.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
        queue.backlog_len(),
        queue.backlog_flat_ixs().first(),
    );
}
