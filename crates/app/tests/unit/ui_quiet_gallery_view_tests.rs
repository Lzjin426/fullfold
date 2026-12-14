use super::*;
use fullfold_core::quiet_gallery::{QuietDocGroup, QuietImage};

fn image(rel: &str) -> QuietImage {
    QuietImage {
        rel: rel.to_string(),
        name: rel.rsplit('/').next().unwrap_or(rel).to_string(),
        mtime: 0,
        size: 1,
        width: 0,
        height: 0,
    }
}

fn sized_image(rel: &str, width: u32, height: u32) -> QuietImage {
    QuietImage {
        width,
        height,
        ..image(rel)
    }
}

fn doc(title: &str, count: usize) -> QuietDocGroup {
    QuietDocGroup {
        doc_rel: format!("{title}.xml"),
        title: title.to_string(),
        folder: String::new(),
        images: (0..count)
            .map(|i| image(&format!(".assets/{title}-{i}.png")))
            .collect(),
    }
}

#[::core::prelude::v1::test]
fn thumb_cache_keeps_hits_and_remembers_failures() {
    let mut cache = QuietThumbCache::new();
    let key = (PathBuf::from(".assets/a.png"), 512u32);
    assert!(cache.get(&key).is_none());
    cache.insert(key.clone(), PathBuf::from("cache/a.jpg"));
    assert_eq!(cache.get(&key), Some(PathBuf::from("cache/a.jpg")));
    let failed = (PathBuf::from(".assets/b.png"), 512u32);
    cache.mark_failed(failed.clone());
    assert!(cache.failed(&failed));
    assert!(cache.get(&failed).is_none());
    // SVG 直接给原图路径，不排队缩略图任务。
    let svg = QuietImage {
        rel: ".assets/logo.svg".into(),
        name: "logo.svg".into(),
        mtime: 0,
        size: 1,
        width: 0,
        height: 0,
    };
    let bg = crate::bg::Bg::start();
    let thumb = cache.thumb(&svg, 0, std::path::Path::new("C:/quiet"), &bg, 512);
    assert_eq!(thumb, Some(PathBuf::from("C:/quiet/.assets/logo.svg")));
}

#[::core::prelude::v1::test]
fn thumb_cache_is_bounded_lru_and_never_clears_whole_table() {
    let mut cache = QuietThumbCache::new();
    for i in 0..QUIET_THUMB_CAP {
        cache.insert((PathBuf::from(format!("p{i}.png")), 512), PathBuf::from("x.jpg"));
    }
    assert_eq!(cache.entries.len(), QUIET_THUMB_CAP);
    // 超上限只淘汰最久未用的一张，其余仍在（旧实现在这里整表清零、滚动闪白）。
    cache.insert(
        (PathBuf::from("fresh.png"), 512),
        PathBuf::from("fresh.jpg"),
    );
    assert_eq!(cache.entries.len(), QUIET_THUMB_CAP);
    assert!(!cache.entries.contains_key(&(PathBuf::from("p0.png"), 512)));
    assert!(cache
        .entries
        .contains_key(&(PathBuf::from("fresh.png"), 512)));
    assert!(cache
        .entries
        .contains_key(&(PathBuf::from(format!("p{}.png", QUIET_THUMB_CAP - 1)), 512)));
    // 访问过的旧条目会被移到队尾，下一次淘汰换别人。
    let touched = (PathBuf::from("p1.png"), 512u32);
    assert!(cache.get(&touched).is_some());
    cache.insert((PathBuf::from("fresh2.png"), 512), PathBuf::from("fresh2.jpg"));
    assert!(cache.entries.contains_key(&touched), "刚访问过的条目不能被淘汰");
    assert!(!cache.entries.contains_key(&(PathBuf::from("p2.png"), 512)));
}

#[::core::prelude::v1::test]
fn thumb_queue_bounds_inflight_and_cancels_outside_window() {
    let bg = crate::bg::Bg::start();
    let mut cache = QuietThumbCache::new();
    for i in 0..QUIET_THUMB_INFLIGHT {
        cache.request(
            &(PathBuf::from(format!("busy{i}.png")), 512),
            i,
            &bg,
            QuietThumbPriority::Visible,
        );
    }
    assert_eq!(
        cache.pending.len(),
        QUIET_THUMB_INFLIGHT,
        "后台在途槽位必须有上限"
    );
    for i in QUIET_THUMB_INFLIGHT..QUIET_THUMB_INFLIGHT + 6 {
        cache.request(
            &(PathBuf::from(format!("ahead{i}.png")), 512),
            i,
            &bg,
            QuietThumbPriority::Prefetch,
        );
    }
    assert_eq!(cache.queue.len(), 6, "槽位占满后的请求留在 UI 队列");
    // 预览类固定请求不被换窗取消。
    cache.request_pinned(&(PathBuf::from("pinned.png"), 512), &bg);
    assert_eq!(cache.queue.len(), 7);
    // 平铺下标 0..10 之外（10、11、12、13）的排队项在换窗后被取消。
    cache.cancel_outside(0, 10);
    let left: Vec<usize> = cache.queue.iter().map(|(_, _, ix)| *ix).collect();
    assert_eq!(
        left,
        vec![QUIET_THUMB_PINNED, QUIET_THUMB_INFLIGHT, QUIET_THUMB_INFLIGHT + 1],
        "固定请求保留，窗口内的排队请求保序保留，窗口外取消"
    );
}

#[::core::prelude::v1::test]
fn visible_request_promotes_queued_prefetch_without_duplicates() {
    let bg = crate::bg::Bg::start();
    let mut cache = QuietThumbCache::new();
    for i in 0..QUIET_THUMB_INFLIGHT {
        cache.request(
            &(PathBuf::from(format!("busy{i}.png")), 512),
            i,
            &bg,
            QuietThumbPriority::Visible,
        );
    }
    let promoted = (PathBuf::from("far.png"), 512u32);
    cache.request(&promoted, 100, &bg, QuietThumbPriority::Prefetch);
    cache.request(
        &(PathBuf::from("other.png"), 512u32),
        101,
        &bg,
        QuietThumbPriority::Prefetch,
    );
    assert_eq!(cache.queue.len(), 2);
    // 同一键以可见身份再请求：不重复入队，并插到队首（下一批先发）。
    cache.request(&promoted, 100, &bg, QuietThumbPriority::Visible);
    assert_eq!(cache.queue.len(), 2);
    assert_eq!(
        cache.queue.front().map(|(k, px, _)| (k.clone(), *px)),
        Some(promoted),
    );
    // 已缓存的键不再入队。
    cache.insert((PathBuf::from("cached.png"), 512u32), PathBuf::from("c.jpg"));
    cache.request(
        &(PathBuf::from("cached.png"), 512u32),
        102,
        &bg,
        QuietThumbPriority::Visible,
    );
    assert_eq!(cache.queue.len(), 2);
}

#[::core::prelude::v1::test]
fn observe_visible_tracks_scroll_direction_and_resets_on_clear() {
    let mut cache = QuietThumbCache::new();
    assert_eq!(cache.observe_visible(10), 1, "首次进入按向下预取");
    assert_eq!(cache.observe_visible(12), 1);
    assert_eq!(cache.observe_visible(7), -1, "向上滚动应切换方向");
    assert_eq!(cache.observe_visible(7), -1, "停住时沿用上次方向");
    cache.clear();
    assert_eq!(cache.observe_visible(20), 1, "清空后回到默认向下");
}

#[::core::prelude::v1::test]
fn flatten_dedupes_and_sorts_by_name_then_path() {
    // a.png 同时被两篇文档引用：平铺后只能出现一次；顺序按文件名（忽略大小写）。
    let gallery = QuietGallery {
        groups: vec![
            doc("a", 2),
            QuietDocGroup {
                doc_rel: "b.xml".into(),
                title: "b".into(),
                folder: String::new(),
                images: vec![image(".assets/a-1.png"), image(".assets/Zeta.png")],
            },
        ],
        uncategorized: vec![
            image(".assets/a-0.png"),
            image(".assets/alpha.png"),
            image(".assets/Beta.PNG"),
        ],
        total_images: 5,
        docs_total: 2,
    };
    let flat = flatten_quiet_images(&gallery);
    let rels: Vec<&str> = flat.iter().map(|i| i.rel.as_str()).collect();
    assert_eq!(
        rels,
        vec![
            ".assets/a-0.png",
            ".assets/a-1.png",
            ".assets/alpha.png",
            ".assets/Beta.PNG",
            ".assets/Zeta.png",
        ],
        "应跨分组去重并按文件名稳定排序"
    );
    // 同一输入重复调用顺序一致（稳定）。
    assert_eq!(flatten_quiet_images(&gallery), flat);
    assert!(flatten_quiet_images(&QuietGallery::default()).is_empty());
}

#[::core::prelude::v1::test]
fn flat_rows_chunk_all_images_by_columns() {
    assert!(build_flat_rows(0, 4).is_empty());
    assert_eq!(
        build_flat_rows(5, 3),
        vec![QuietFlatRow { start: 0 }, QuietFlatRow { start: 3 }]
    );
    assert_eq!(build_flat_rows(3, 3).len(), 1);
    // 零列按 1 列兜底：每张图各占一行。
    assert_eq!(build_flat_rows(3, 0).len(), 3);
}

#[::core::prelude::v1::test]
fn layout_metrics_match_gallery_engine() {
    // 列表模式：单列全宽。
    let (mode, cols, tile_w) = quiet_layout_metrics(1200.0, 2, 200.0);
    assert_eq!((mode, cols), (2, 1));
    assert!((tile_w - (1200.0 - crate::GRID_PAD_X * 2.0)).abs() < 0.5);
    // 瀑布流：列数按目标宽求整（与图库同一公式），夹在 2..=9。
    let (_, cols, tile_w) = quiet_layout_metrics(1200.0, 0, 200.0);
    assert_eq!(cols, 6);
    assert!((tile_w - 184.67).abs() < 0.5, "tile_w={tile_w}");
    // 密度滑块两端：更小的目标宽 → 更多列；更大的目标宽 → 更少列。
    let (_, cols_small, _) = quiet_layout_metrics(1200.0, 0, 145.0);
    let (_, cols_big, _) = quiet_layout_metrics(1200.0, 0, 355.0);
    assert!(cols_small > cols_big, "{cols_small} vs {cols_big}");
    // 极窄窗口：与图库一致兜底 2 列。
    let (_, cols, _) = quiet_layout_metrics(300.0, 0, 200.0);
    assert_eq!(cols, 2);
    // 密度值越界会被夹紧（145–355 口径外的输入不改变列数上限行为）。
    let (_, c1, _) = quiet_layout_metrics(1200.0, 0, 10.0);
    let (_, c2, _) = quiet_layout_metrics(1200.0, 0, 145.0);
    assert_eq!(c1, c2);
}

#[::core::prelude::v1::test]
fn waterfall_uses_real_aspect_ratio_and_keeps_bottom_safe_area() {
    // 200px 宽：2:1 → 100 高；1:2 → 400 高；未知尺寸按正方形 200 高。
    let images = vec![
        sized_image(".assets/wide.png", 2000, 1000),
        sized_image(".assets/tall.png", 1000, 2000),
        image(".assets/unknown.png"),
    ];
    assert_eq!(quiet_card_h(&images[0], 200.0), 100.0);
    assert_eq!(quiet_card_h(&images[1], 200.0), 400.0);
    assert_eq!(quiet_card_h(&images[2], 200.0), 200.0);
    // 极端长图被夹紧，绝不把一列拉出天际。
    assert_eq!(quiet_card_h(&sized_image("x.png", 100, 100_000), 200.0), 1200.0);
    let masonry = build_quiet_masonry(&images, 2, 200.0, crate::TOP_SAFE_H);
    assert_eq!(masonry.cards.len(), 3);
    // 第 3 张放进较矮的那一列（第一张所在列），而不是永远按行切。
    assert!(masonry.cards[2].y > crate::TOP_SAFE_H);
    assert!(
        masonry.total_h >= crate::TOP_SAFE_H + 400.0 + crate::BOTTOM_SAFE_H,
        "总高必须覆盖最高列 + 底部浮岛安全区：{}",
        masonry.total_h
    );
    assert!(!masonry.bands.is_empty());
    // 行/列表模式的首尾都是安全区占位，数据行按列切。
    let rows = build_quiet_rows(7, 1, 3, 200.0);
    assert_eq!(rows.first().unwrap().1, usize::MAX, "顶部工具栏安全区");
    assert_eq!(rows.last().unwrap().1, usize::MAX, "底部浮岛安全区");
    assert_eq!(rows.iter().filter(|(_, n)| *n == 3).count(), 3);
}

#[::core::prelude::v1::test]
fn repo_id_strips_windows_verbatim_prefix() {
    // verbatim 前缀一律剥掉；Windows 再统一小写（canonicalize 本身按平台行为）。
    let id = quiet_repo_id(r"\\?\C:\tmp\NotExistingDir\Lib");
    assert!(!id.starts_with("//?/"), "不应保留 verbatim 前缀：{id}");
    if crate::platform::caps().case_insensitive_fs {
        assert_eq!(id, "c:/tmp/notexistingdir/lib");
    } else {
        assert_eq!(id, "C:/tmp/NotExistingDir/Lib");
    }
}

#[::core::prelude::v1::test]
fn push_quiet_repo_dedupes_by_path_and_allows_same_name() {
    let base = std::env::temp_dir().join(format!(
        "fullfold_qg_repos_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    let lib_a = base.join("doc");
    let lib_b = base.join("工作 库");
    std::fs::create_dir_all(&lib_a).unwrap();
    std::fs::create_dir_all(&lib_b).unwrap();

    let mut repos: Vec<QuietRepo> = Vec::new();
    let (ix, added) = push_quiet_repo(&mut repos, fullfold_core::config::settings::ExternalRepoKind::Quiet, "doc", &lib_a.display().to_string());
    assert!(added);
    assert_eq!(ix, 0);
    assert!(repos[0].available, "已存在的目录应可用");

    // 同一路径再导入：命中已有条目，不重复。
    let (ix2, added2) = push_quiet_repo(&mut repos, fullfold_core::config::settings::ExternalRepoKind::Quiet, "别名", &lib_a.display().to_string());
    assert!(!added2);
    assert_eq!(ix2, 0);
    // 同名不同路径：允许同时挂载（Quiet 里两个库可以同名）。
    let (ix3, added3) = push_quiet_repo(&mut repos, fullfold_core::config::settings::ExternalRepoKind::Quiet, "doc", &lib_b.display().to_string());
    assert!(added3);
    assert_eq!(ix3, 1);
    assert_eq!(repos.len(), 2);
    assert_ne!(repos[0].id, repos[1].id, "不同仓库 id 必须不同");
    assert_eq!(repos[1].name, "doc");

    // 不存在的目录：条目仍可创建，但标记为失联。
    let missing = base.join("missing");
    let mut repos2 = Vec::new();
    push_quiet_repo(&mut repos2, fullfold_core::config::settings::ExternalRepoKind::Quiet, "lost", &missing.display().to_string());
    assert!(!repos2[0].available);
    assert!(!quiet_repo_available(&missing.display().to_string()));
    assert!(quiet_repo_available(&lib_a.display().to_string()));

    // 每个仓库的缓存文件名不同且可安全落盘。
    let cache_a = quiet_repo_cache_name(&repos[0].id);
    let cache_b = quiet_repo_cache_name(&repos[1].id);
    assert_ne!(cache_a, cache_b);
    assert!(cache_a.starts_with("quiet-gallery-") && cache_a.ends_with(".json"));
    assert!(!cache_a.contains(['/', '\\', ' ', ':']), "{cache_a}");

    let _ = std::fs::remove_dir_all(&base);
}

#[::core::prelude::v1::test]
fn quiet_hippo_tilts_at_rest_and_faces_front_on_hover_or_selection() {
    // 三态：静置歪头 -10°~-12°；悬停中转身；选中态直接正面 0°。
    let rest_deg = crate::motion::quiet_hippo_angle(quiet_icon_upright(false, 0.0)).to_degrees();
    assert!(
        (-12.0..=-10.0).contains(&rest_deg),
        "静置应歪头：{rest_deg}"
    );
    let hover_deg =
        crate::motion::quiet_hippo_angle(quiet_icon_upright(false, 0.5)).to_degrees();
    assert!(
        hover_deg > rest_deg && hover_deg.abs() < 6.0,
        "悬停中途应朝正面转：{hover_deg}"
    );
    let hover_end =
        crate::motion::quiet_hippo_angle(quiet_icon_upright(false, 1.0)).to_degrees();
    assert!(hover_end.abs() < 1.0, "悬停到顶应正面：{hover_end}");
    let selected_deg =
        crate::motion::quiet_hippo_angle(quiet_icon_upright(true, 0.0)).to_degrees();
    assert!(selected_deg.abs() < 1.0, "选中态必须正面朝屏：{selected_deg}");
    // 图标切换逻辑：进度不同 → 角度不同（侧栏行据此驱动同一枚河马线稿）。
    assert_ne!(
        crate::motion::quiet_hippo_angle(0.0).to_bits(),
        crate::motion::quiet_hippo_angle(1.0).to_bits()
    );
}

#[::core::prelude::v1::test]
fn paused_scan_stays_paused_after_canceled_message() {
    // 手动「暂停扫描」先落 Paused；后台随后回 QuietGalleryCanceled 时不能误落空态。
    let mut phase = QuietGalleryPhase::Paused;
    phase.settle_after_cancel();
    assert!(matches!(phase, QuietGalleryPhase::Paused));

    let mut loading = QuietGalleryPhase::Loading;
    loading.settle_after_cancel();
    assert!(matches!(loading, QuietGalleryPhase::Hidden));
}
