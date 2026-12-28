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
        is_video: false, is_screenshot: false, is_live_photo: false,
        duration_ms: 0,
        favorite: false,
        source_id: String::new(),
        source_tags: Vec::new(),
        source_folder: String::new(),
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
        is_video: false, is_screenshot: false, is_live_photo: false,
        duration_ms: 0,
        favorite: false,
        source_id: String::new(),
        source_tags: Vec::new(),
        source_folder: String::new(),
    };
    let bg = crate::bg::Bg::start();
    let thumb = cache.thumb(&svg, 0, std::path::Path::new("C:/quiet"), &bg, 512, false);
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
fn cloud_thumb_is_deduped_from_request_and_pump_until_explicit_refresh() {
    let bg = crate::bg::Bg::start();
    let mut cache = QuietThumbCache::new();
    cache.set_cache_root(PathBuf::from("/tmp/fullfold-cache-test"));
    let cloud = QuietImage {
        rel: "cloud.png".into(),
        name: "cloud.png".into(),
        mtime: 0,
        size: 1,
        width: 0,
        height: 0,
        is_video: false, is_screenshot: false, is_live_photo: false,
        duration_ms: 0,
        favorite: false,
        source_id: String::new(),
        source_tags: Vec::new(),
        source_folder: String::new(),
    };
    let root = std::path::Path::new("/tmp");
    let key = (cloud.thumb_source(root), 512u32);
    cache.mark_cloud(key.clone());
    assert!(cache.cloud(&key));

    // 已标 cloud：request 绝不入队/派发。
    cache.request(&key, 0, &bg, QuietThumbPriority::Visible);
    assert!(cache.queue.is_empty(), "cloud 键不能重新入队");
    assert!(cache.pending.is_empty(), "cloud 键不能重新派发");
    assert!(!bg.busy(), "cloud 去重后不应发送后台任务");

    // 即使队列里残留同键旧项，pump 也必须跳过，绝不重复请求。
    cache.queue.push_back((key.0.clone(), key.1, 0));
    cache.pump(&bg);
    assert!(cache.queue.is_empty());
    assert!(cache.pending.is_empty());
    assert!(!bg.busy());

    // 卡片渲染路径（thumb）同样不会因 cloud 状态每帧重复请求。
    for _ in 0..5 {
        assert!(cache.thumb(&cloud, 0, root, &bg, 512, false).is_none());
    }
    assert!(cache.queue.is_empty());
    assert!(cache.pending.is_empty());
    assert!(!bg.busy());

    // 显式刷新/失效后 cloud 状态清除，允许重新请求一次。
    let mut invalidated = std::collections::HashSet::new();
    invalidated.insert(key.0.clone());
    cache.invalidate_paths(&invalidated);
    assert!(!cache.cloud(&key));
    cache.request(&key, 0, &bg, QuietThumbPriority::Visible);
    assert_eq!(cache.pending.len(), 1, "显式刷新后应重新派发一次");
    // 切仓库取消并推进代际：旧结果即使到达也不被接受。
    let generation = cache.generation();
    cache.cancel_inflight();
    assert!(!cache.accept_result(&key.0, key.1, generation));
    assert!(cache.pending.is_empty());
}

#[::core::prelude::v1::test]
fn observe_visible_tracks_scroll_direction_and_resets_on_clear() {
    let mut cache = QuietThumbCache::new();
    assert_eq!(cache.observe_visible(10), 1, "首次进入按向下预取");
    assert_eq!(cache.observe_visible(12), 1);
    assert_eq!(cache.observe_visible(7), -1, "向上滚动应切换方向");
    assert_eq!(cache.observe_visible(7), -1, "停住时沿用上次方向");
    assert_eq!(cache.observe_timeline_scroll(500.0), 1);
    assert_eq!(cache.observe_timeline_scroll(480.0), -1, "时间线按像素识别向上滚动");
    assert_eq!(cache.observe_timeline_scroll(480.2), -1, "微小抖动保持上次方向");
    cache.clear();
    assert_eq!(cache.observe_visible(20), 1, "清空后回到默认向下");
    assert_eq!(cache.observe_timeline_scroll(500.0), 1, "清空后时间线方向也复位");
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
    let rows = build_quiet_rows(7, 1, 3, 200.0, crate::TOP_SAFE_H);
    assert_eq!(rows.first().unwrap().1, usize::MAX, "顶部工具栏安全区");
    assert_eq!(rows.last().unwrap().1, usize::MAX, "底部浮岛安全区");
    assert_eq!(rows.iter().filter(|(_, n)| *n == 3).count(), 3);
}

#[::core::prelude::v1::test]
fn repo_id_strips_windows_verbatim_prefix() {
    use fullfold_core::quiet_gallery::{strip_verbatim_path, strip_verbatim_text};

    // v0.1.9 契约：verbatim 前缀一律剥掉；Windows 再统一小写（canonicalize 本身按平台行为）。
    let id = quiet_repo_id(r"\\?\C:\tmp\NotExistingDir\Lib");
    assert!(!id.starts_with("//?/"), "不应保留 verbatim 前缀：{id}");
    assert!(!id.contains("//?/"), "不应在任意位置保留 verbatim 前缀：{id}");
    if crate::platform::caps().case_insensitive_fs {
        assert_eq!(id, "c:/tmp/notexistingdir/lib");
    } else {
        assert_eq!(id, "C:/tmp/NotExistingDir/Lib");
    }

    // UNC verbatim 与正斜杠写法同样跨平台剥离；仅 Windows 小写。
    let unc = quiet_repo_id(r"\\?\UNC\Server\Share\Lib");
    let lower_unc = quiet_repo_id(r"\\?\unc\Server\Share\Lib");
    let fwd_unc = quiet_repo_id("//?/UNC/Server/Share/Lib");
    let fwd_drive = quiet_repo_id("//?/C:/tmp/NotExistingDir/Lib");
    assert!(!unc.contains("//?/") && !lower_unc.contains("//?/") && !fwd_unc.contains("//?/"));
    assert_eq!(lower_unc, unc);
    assert_eq!(fwd_unc, unc);
    assert_eq!(fwd_drive, id);
    if crate::platform::caps().case_insensitive_fs {
        assert_eq!(unc, "//server/share/lib");
    } else {
        assert_eq!(unc, "//Server/Share/Lib");
    }

    // 非 verbatim 的 Windows 绝对路径在 POSIX 上也不能拼 cwd；盘符/UNC 末尾斜杠归一。
    let drive = quiet_repo_id(r"C:\tmp\NotExistingDir\Lib");
    let raw_unc = quiet_repo_id(r"\\Server\Share\Lib");
    assert_eq!(drive, id);
    assert_eq!(raw_unc, unc);
    let drive_root = quiet_repo_id(r"\\?\C:\");
    let unc_root = quiet_repo_id(r"\\?\UNC\Server\Share\");
    if crate::platform::caps().case_insensitive_fs {
        assert_eq!(drive_root, "c:/");
        assert_eq!(unc_root, "//server/share");
    } else {
        assert_eq!(drive_root, "C:/");
        assert_eq!(unc_root, "//Server/Share");
    }

    // 纯文本剥离辅助仍保持跨平台行为（不经文件系统）。
    assert_eq!(
        strip_verbatim_text(r"\\?\C:\tmp\NotExistingDir\Lib"),
        r"C:\tmp\NotExistingDir\Lib"
    );
    assert_eq!(
        strip_verbatim_text(r"\\?\UNC\server\share\Lib"),
        r"\\server\share\Lib"
    );
    assert!(!strip_verbatim_path(std::path::Path::new(r"\\?\C:\tmp\NotExistingDir\Lib"))
        .to_string_lossy()
        .starts_with(r"\\?\"));

    if crate::platform::caps().case_insensitive_fs {
        // Windows（caps 大小写不敏感，仅 Windows 为 true）：普通盘符路径同样小写归一。
        assert_eq!(
            quiet_repo_id(r"C:\Tmp\NotExistingDir\Lib"),
            "c:/tmp/notexistingdir/lib"
        );

        // 正常 Windows canonicalize：真实目录返回 `\\?\C:\...`，剥前缀后小写。
        let base = std::env::temp_dir().join(format!(
            "fullfold_repo_id_win_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let canonical = strip_verbatim_path(&std::fs::canonicalize(&base).unwrap());
        let expected = canonical
            .to_string_lossy()
            .replace('\\', "/")
            .to_ascii_lowercase();
        assert!(!expected.starts_with("//?/"));
        assert_eq!(quiet_repo_id(&base.display().to_string()), expected);
        assert_eq!(quiet_repo_id(&canonical.display().to_string()), expected);
        let _ = std::fs::remove_dir_all(&base);
    } else {
        // POSIX（含 macOS：caps 的 case_insensitive_fs 仅 Windows 为 true，macOS 即便
        // APFS 大小写不敏感也不在此小写）：真实相对路径仍按本机规则 canonicalize。
        let cwd = std::env::current_dir().unwrap();

        // 真实 POSIX 相对目录：存在时经 canonicalize 解析到物理路径，大小写保持原样。
        let base = std::env::temp_dir().join(format!(
            "fullfold_repo_id_posix_{}_MixedCase",
            std::process::id()
        ));
        let lib = base.join("Lib");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&lib).unwrap();
        let canonical = std::fs::canonicalize(&lib).unwrap();
        let expected = canonical.to_string_lossy().replace('\\', "/");
        assert!(expected.ends_with("MixedCase/Lib"), "{expected}");
        assert_eq!(quiet_repo_id(&lib.to_string_lossy()), expected);

        let base_canonical = std::fs::canonicalize(&cwd).unwrap();
        let base_components: Vec<_> = base_canonical.components().collect();
        let target_components: Vec<_> = canonical.components().collect();
        let common = base_components
            .iter()
            .zip(&target_components)
            .take_while(|(a, b)| a == b)
            .count();
        let mut rel = std::path::PathBuf::new();
        for _ in common..base_components.len() {
            rel.push("..");
        }
        for comp in &target_components[common..] {
            rel.push(comp.as_os_str());
        }
        assert_eq!(
            quiet_repo_id(&rel.to_string_lossy()),
            expected,
            "存在的相对目录应 canonicalize 为物理路径并保留大小写"
        );

        // 不存在的相对目录仍按 cwd 词法归一。
        let missing = format!("fullfold_repo_id_missing_{}/Lib", std::process::id());
        let missing_expected = cwd
            .join(&missing)
            .to_string_lossy()
            .replace('\\', "/");
        assert_eq!(quiet_repo_id(&missing), missing_expected);
        let _ = std::fs::remove_dir_all(&base);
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

fn quiet_state_for_test() -> crate::state::quiet::QuietState {
    crate::state::quiet::QuietState {
        phase: QuietGalleryPhase::Hidden,
        root: None,
        pending: false,
        repos: Vec::new(),
        repo_counts: HashMap::new(),
        count_scans_inflight: std::collections::HashMap::new(),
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
        apple: crate::state::quiet::ApplePhotosState::default(),
        external_tags: Default::default(),
        folder_filter: Default::default(),
        pending_reveal: None,
        eagle_folders: None,
    }
}

fn gallery_with(doc_title: &str, rel: &str, mtime: i64) -> QuietGallery {
    QuietDocGroup {
        doc_rel: format!("{doc_title}.xml"),
        title: doc_title.to_string(),
        folder: String::new(),
        images: vec![QuietImage {
            rel: rel.to_string(),
            name: rel.rsplit('/').next().unwrap_or(rel).to_string(),
            mtime,
            size: 10,
            width: 0,
            height: 0,
            is_video: false, is_screenshot: false, is_live_photo: false,
            duration_ms: 0,
            favorite: false,
            source_id: String::new(),
        source_tags: Vec::new(),
        source_folder: String::new(),
        }],
    }
    .into_gallery()
}

trait IntoGallery {
    fn into_gallery(self) -> QuietGallery;
}

impl IntoGallery for QuietDocGroup {
    fn into_gallery(self) -> QuietGallery {
        QuietGallery {
            total_images: self.images.len(),
            groups: vec![self],
            uncategorized: Vec::new(),
            docs_total: 1,
        }
    }
}

#[::core::prelude::v1::test]
fn memory_snapshots_switch_instantly_and_keep_scroll() {
    use crate::state::quiet::{QuietEntry, QuietRepoSnapshot};

    let mut state = quiet_state_for_test();
    let root = PathBuf::from("C:/quiet");
    let gallery_a = gallery_with("a", ".assets/a.png", 1);
    let gallery_b = gallery_with("b", ".assets/b.png", 2);
    let snap = |gallery: QuietGallery, scroll_y: f32| QuietRepoSnapshot {
        root: root.clone(),
        gallery: Rc::new(gallery),
        flat: Rc::new(Vec::new()),
        owners: Rc::new(HashMap::new()),
        scroll_y,
        scan_ms: 10,
        cache_used: true,
        eagle_folders: None,
    };
    state.memory.insert("a".into(), snap(gallery_a.clone(), 420.0));
    state.memory.insert("b".into(), snap(gallery_b.clone(), 35.0));

    // 命中内存：直接 Ready，不经过 Loading，并恢复上次滚动位置。
    assert_eq!(state.begin_repo("a", None), QuietEntry::Memory);
    assert!(matches!(&state.phase, QuietGalleryPhase::Ready(_)));
    assert_eq!(state.phase.total(), Some(1));
    assert_eq!(state.pending_scroll_y, Some(420.0));
    assert!(state.pending, "命中缓存也要后台静默核对");

    // 切到另一个仓库：同样 0ms 原画面 + 自己的滚动位置。
    assert_eq!(state.begin_repo("b", None), QuietEntry::Memory);
    assert_eq!(state.pending_scroll_y, Some(35.0));
    assert!(matches!(&state.phase, QuietGalleryPhase::Ready(g) if g.groups[0].title == "b"));
    // 切走时已把 A 的画面记回内存缓存。
    assert!(state.has_snapshot("a") && state.has_snapshot("b"));
}

#[::core::prelude::v1::test]
fn disk_preheat_enters_ready_directly_and_zero_cache_shows_loading() {
    use crate::state::quiet::QuietEntry;

    let base = std::env::temp_dir().join(format!(
        "fullfold_qg_preheat_app_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("lib");
    let cache = base.join("cache/gallery.json");
    std::fs::create_dir_all(root.join(".assets")).unwrap();
    std::fs::create_dir_all(root.join("子目录")).unwrap();
    std::fs::write(root.join(".assets/preview 1.png"), b"x").unwrap();
    std::fs::write(
        root.join("子目录/文档 一.xml"),
        br#"<doc><img src="../.assets/preview 1.png"/></doc>"#,
    )
    .unwrap();
    let scan = fullfold_core::quiet_gallery::scan(&root, Some(&cache)).unwrap();
    assert_eq!(scan.gallery.total_images, 1);

    // 磁盘缓存命中：直接 Ready（不闪 Loading），画面数据与扫描结果一致。
    let (cached_root, cached) =
        fullfold_core::quiet_gallery::load_cached_gallery(&cache, &root).expect("应有磁盘缓存");
    let mut state = quiet_state_for_test();
    assert_eq!(
        state.begin_repo("repo-a", Some((cached_root, cached.clone()))),
        QuietEntry::Disk
    );
    assert!(
        matches!(&state.phase, QuietGalleryPhase::Ready(_)),
        "磁盘预热必须直接进入 Ready，而不是 Loading"
    );
    assert_eq!(state.flat.len(), 1);
    assert!(state.owners.contains_key(".assets/preview 1.png"));

    // 零缓存首次接入：才落骨架 Loading 态。
    let mut fresh = quiet_state_for_test();
    assert_eq!(fresh.begin_repo("repo-b", None), QuietEntry::Skeleton);
    assert!(matches!(fresh.phase, QuietGalleryPhase::Loading));
    let _ = std::fs::remove_dir_all(&base);
}

#[::core::prelude::v1::test]
fn unchanged_scan_keeps_scroll_and_layout_while_changes_invalidate_only_changed_thumbs() {
    let root = PathBuf::from("C:/quiet");
    let mut state = quiet_state_for_test();
    let mut gallery = gallery_with("a", ".assets/a.png", 1);
    gallery.groups[0].images.push(QuietImage {
        rel: ".assets/keep.png".into(),
        name: "keep.png".into(),
        mtime: 1,
        size: 10,
        width: 0,
        height: 0,
        is_video: false, is_screenshot: false, is_live_photo: false,
        duration_ms: 0,
        favorite: false,
        source_id: String::new(),
        source_tags: Vec::new(),
        source_folder: String::new(),
    });
    gallery.total_images = 2;
    state.show_cached_gallery("repo", root.clone(), gallery.clone());
    state.pending_scroll_y = None;
    state.scroll.set_offset(point(px(0.), px(-320.)));
    let scroll_before = state.scroll_top();
    assert!(scroll_before > 0.0, "测试需先把滚动位置拨离顶部：{scroll_before}");
    let epoch = state.epoch;
    let layout_key = state.layout_key;

    // 无差异增量扫：不重排、不动滚动。
    assert!(!state.commit_scan("repo", root.clone(), gallery.clone()));
    assert_eq!(state.epoch, epoch, "无差异不应触发重排");
    assert_eq!(state.layout_key, layout_key);
    assert_eq!(state.pending_scroll_y, None);
    assert_eq!(state.scroll_top(), scroll_before, "无差异绝不重置滚动位置");

    // 有差异：恢复当前滚动位置，只淘汰变化图片的缩略图。
    let a = root.join(".assets/a.png");
    let keep = root.join(".assets/keep.png");
    state.thumbs.insert((a.clone(), 512), PathBuf::from("old-a.jpg"));
    state.thumbs.insert((keep.clone(), 512), PathBuf::from("keep.jpg"));
    let mut changed = gallery_with("a", ".assets/a.png", 99);
    changed.groups[0].images.push(QuietImage {
        rel: ".assets/keep.png".into(),
        name: "keep.png".into(),
        mtime: 1,
        size: 10,
        width: 0,
        height: 0,
        is_video: false, is_screenshot: false, is_live_photo: false,
        duration_ms: 0,
        favorite: false,
        source_id: String::new(),
        source_tags: Vec::new(),
        source_folder: String::new(),
    });
    changed.total_images = 2;
    assert!(state.commit_scan("repo", root.clone(), changed));
    assert_eq!(state.epoch, epoch + 1);
    assert_eq!(
        state.pending_scroll_y,
        Some(scroll_before),
        "有变化也要保留用户滚动位置"
    );
    assert!(!state.thumbs.entries.contains_key(&(a, 512)), "变化图片缩略图应失效");
    assert!(state.thumbs.entries.contains_key(&(keep, 512)), "未变化图片缩略图不应被清掉");
}

#[::core::prelude::v1::test]
fn apple_snapshot_reuses_list_rejects_unverified_and_clears_on_forget() {
    use crate::state::quiet::{MAX_SNAPSHOT_IMAGES};
    use crate::ui::quiet_gallery_view::QuietRepo;
    use fullfold_core::apple_photos::PhotoPermission;
    use fullfold_core::config::settings::{ExternalRepoKind, APPLE_PHOTOS_REPO_PATH};

    let mut state = quiet_state_for_test();
    state.repos.push(QuietRepo {
        id: "apple".into(),
        name: "Apple".into(),
        path: APPLE_PHOTOS_REPO_PATH.into(),
        color: None,
        kind: ExternalRepoKind::ApplePhotos,
        available: true,
    });
    state.loaded_repo = Some("apple".into());
    state.root = Some(PathBuf::from(APPLE_PHOTOS_REPO_PATH));
    let gallery = gallery_with("all", ".assets/a.png", 1);
    state.phase = QuietGalleryPhase::Ready(Rc::new(gallery.clone()));
    state.flat = Rc::new(flatten_quiet_images(&gallery));
    state.owners = Rc::new(quiet_owners(&gallery));
    state.scroll.set_offset(point(px(0.), px(-321.)));

    // 未核验授权时绝不缓存 Apple 清单。
    state.remember_active_snapshot();
    assert!(!state.has_snapshot("apple"));
    state.apple.permission_checked = true;
    state.apple.permission = PhotoPermission::Authorized;
    state.remember_active_snapshot();
    assert!(state.has_snapshot("apple"));

    // 恢复复用 Rc 清单指针并带回滚动位置，不深拷贝整个列表。
    let mut restored = quiet_state_for_test();
    restored.repos = state.repos.clone();
    restored.memory.insert(
        "apple".into(),
        state.memory.get("apple").unwrap().clone(),
    );
    restored.apple.permission_checked = true;
    restored.apple.permission = PhotoPermission::Authorized;
    assert!(restored.restore_snapshot("apple"));
    assert_eq!(restored.pending_scroll_y, Some(321.0));
    assert!(matches!(&restored.phase, QuietGalleryPhase::Ready(g) if Rc::ptr_eq(g, &state.memory.get("apple").unwrap().gallery)));
    assert!(Rc::ptr_eq(&restored.flat, &state.flat));

    // 撤权 / 范围变化清理所有 Apple 快照。
    restored.forget_apple_snapshots();
    assert!(!restored.has_snapshot("apple"));

    // 超过单份快照上限的清单不常驻缓存。
    let mut huge = gallery.clone();
    huge.total_images = MAX_SNAPSHOT_IMAGES + 1;
    state.phase = QuietGalleryPhase::Ready(Rc::new(huge));
    state.remember_active_snapshot();
    assert!(!state.has_snapshot("apple"));
}

#[::core::prelude::v1::test]
fn removed_repo_clears_memory_cache() {
    let mut state = quiet_state_for_test();
    state.show_cached_gallery(
        "gone",
        PathBuf::from("C:/quiet"),
        gallery_with("a", ".assets/a.png", 1),
    );
    state.remember_active_snapshot();
    assert!(state.has_snapshot("gone"));
    state.forget_repo("gone");
    assert!(!state.has_snapshot("gone"));
    state.reset_for_library();
    assert!(state.memory.is_empty());
}

#[::core::prelude::v1::test]
fn unmounting_active_eagle_repo_clears_stale_folder_nav() {
    use crate::bg::{EagleFolderNav, EagleFolderNode};
    let mut state = quiet_state_for_test();
    state.show_cached_gallery(
        "eagle",
        PathBuf::from("C:/Summer.library"),
        gallery_with("eagle", "images/a.png", 1),
    );
    state.eagle_folders = Some(EagleFolderNav {
        tree: vec![EagleFolderNode {
            id: "travel".into(),
            name: "Travel".into(),
            path: "Travel".into(),
            children: Vec::new(),
        }],
        by_rel: HashMap::new(),
    });
    // 撤挂其他仓库时不能误清当前 Eagle 文件夹树。
    assert!(!state.hide_if_loaded("other"));
    assert!(state.eagle_folders.is_some());
    // 撤挂当前 Eagle 仓库后隐藏态不再残留旧目录。
    assert!(state.hide_if_loaded("eagle"));
    assert!(state.loaded_repo.is_none());
    assert!(matches!(state.phase, QuietGalleryPhase::Hidden));
    assert!(state.flat.is_empty());
    assert!(state.eagle_folders.is_none());
}

#[::core::prelude::v1::test]
fn canceled_thumb_clears_inflight_without_auto_loop_and_insert_keeps_local_entries() {
    let bg = crate::bg::Bg::start();
    let mut cache = QuietThumbCache::new();
    cache.set_cache_root(PathBuf::from("/tmp/fullfold-cache-test"));
    let source = PathBuf::from("apple-photo://A/L0/CANCEL");
    let key = (source.clone(), 512u32);
    let cancel = Arc::new(AtomicBool::new(false));
    cache.pending.insert(key.clone());
    cache.in_flight.insert(key.clone(), (cache.generation(), cancel.clone()));
    cache.queue.push_back((source.clone(), 512, 0));
    cache.mark_canceled(key.clone());
    assert!(cancel.load(Ordering::Relaxed), "取消应撤销同键在途标志");
    assert!(cache.pending.is_empty() && cache.in_flight.is_empty() && cache.queue.is_empty());
    assert!(cache.canceled(&key));
    assert!(!cache.cloud(&key) && !cache.failed(&key));
    // 自动渲染路径不再请求 / 泵出 / 取图：避免取消终态刷帧自激。
    cache.request(&key, 0, &bg, QuietThumbPriority::Visible);
    cache.queue.push_back((source.clone(), 512, 0));
    cache.pump(&bg);
    let apple = QuietImage {
        source_id: "A/L0/CANCEL".into(),
        ..image("apple-photo/cancel")
    };
    assert!(cache.thumb(&apple, 0, std::path::Path::new("/"), &bg, 512, false).is_none());
    assert!(cache.queue.is_empty() && cache.pending.is_empty() && cache.in_flight.is_empty());
    assert!(!bg.busy(), "取消终态不得自动重发缩略图任务");
    // 成功派生的小图写入缓存后清除旧占位；键值就是真实小图路径。
    let local_small = PathBuf::from("/tmp/fullfold-cache-test/apple-photos/thumbs/x-512.jpg");
    cache.mark_cloud(key.clone());
    assert!(cache.cloud(&key));
    cache.mark_failed(key.clone());
    assert!(cache.failed(&key));
    cache.insert(key.clone(), local_small.clone());
    assert!(!cache.cloud(&key) && !cache.failed(&key) && !cache.canceled(&key));
    assert_eq!(cache.get(&key), Some(local_small.clone()));
    assert_eq!(
        cache.thumb(&apple, 0, std::path::Path::new("/"), &bg, 512, false),
        Some(local_small.clone())
    );
    assert_eq!(cache.get(&(source, 512)), Some(local_small));
    assert!(cache.queue.is_empty() && cache.pending.is_empty() && !bg.busy());
}

#[::core::prelude::v1::test]
fn derived_thumb_request_keeps_existing_local_and_replaces_only_missing_placeholder() {
    let bg = crate::bg::Bg::start();
    let mut cache = QuietThumbCache::new();
    cache.set_cache_root(PathBuf::from("/tmp/fullfold-cache-test"));
    let existing_source = PathBuf::from("/tmp/fullfold-existing-derived.png");
    let existing_key = (existing_source, 512u32);
    let local = PathBuf::from("/tmp/fullfold-local-512.jpg");
    cache.insert(existing_key.clone(), local.clone());
    assert!(!cache.request_derived_thumb(&existing_key, 0, &bg));
    assert_eq!(cache.get(&existing_key), Some(local.clone()), "已有本地缩略图不得被预览替换");
    assert!(cache.queue.is_empty() && cache.pending.is_empty() && cache.in_flight.is_empty());
    assert!(!bg.busy());

    // 缺图 + 云端/失败/取消旧占位：仅清除占位并派发后台派生任务，不把预览路径写入 entries。
    let missing_source = PathBuf::from("/tmp/fullfold-missing-derived.png");
    let missing_key = (missing_source.clone(), 512u32);
    // 三种旧占位集合都要在派发派生任务前清掉（正常流程互斥，这里显式一并覆盖）。
    cache.cloud.insert(missing_key.clone());
    cache.failed.insert(missing_key.clone());
    cache.canceled.insert(missing_key.clone());
    assert!(
        cache.cloud(&missing_key) && cache.failed(&missing_key) && cache.canceled(&missing_key)
    );
    assert!(cache.request_derived_thumb(&missing_key, 0, &bg));
    assert!(!cache.cloud(&missing_key) && !cache.failed(&missing_key) && !cache.canceled(&missing_key));
    assert!(cache.pending(&missing_key), "应派发真实小图派生任务");
    assert!(cache.get(&missing_key).is_none(), "小图未派生完成前不得把预览路径塞进缓存");
}

#[::core::prelude::v1::test]
fn auto_derived_thumb_respects_failed_canceled_terminal_and_keeps_unattempted_sizes() {
    let bg = crate::bg::Bg::start();
    let mut cache = QuietThumbCache::new();
    cache.set_cache_root(PathBuf::from("/tmp/fullfold-cache-test"));
    let source = PathBuf::from("apple-photo://A/L0/AUTO-DERIVE");
    let ok_key = (source.clone(), 128u32);
    let ok_path = PathBuf::from("/tmp/fullfold-derived-128.jpg");
    cache.insert(ok_key.clone(), ok_path.clone());
    let failed_key = (source.clone(), 256u32);
    cache.mark_failed(failed_key.clone());
    let canceled_key = (source.clone(), 512u32);
    cache.mark_canceled(canceled_key.clone());

    // 模拟每帧渲染反复走自动派生：成功 / 失败 / 取消终态都不得被清掉或重新排队。
    for _ in 0..4 {
        assert!(!cache.request_derived_thumb_auto(&ok_key, 0, &bg));
        assert!(!cache.request_derived_thumb_auto(&failed_key, 0, &bg));
        assert!(!cache.request_derived_thumb_auto(&canceled_key, 0, &bg));
    }
    assert_eq!(cache.get(&ok_key), Some(ok_path.clone()));
    assert!(cache.failed(&failed_key));
    assert!(cache.canceled(&canceled_key));
    assert!(cache.queue.is_empty() && cache.pending.is_empty() && cache.in_flight.is_empty());
    assert!(!bg.busy(), "失败 / 取消终态不得因自动派生反复派发");

    // 云端占位说明本地原始缩略图不可取：已有本地预览仍可转为一次派生并清 cloud。
    let cloud_key = (source.clone(), 1024u32);
    cache.mark_cloud(cloud_key.clone());
    assert!(cache.request_derived_thumb_auto(&cloud_key, 0, &bg));
    assert!(!cache.cloud(&cloud_key), "本地预览派生应清除云端占位");
    assert!(cache.pending_or_queued(&cloud_key));
    assert!(cache.failed(&failed_key));
    assert!(cache.canceled(&canceled_key));
    assert_eq!(cache.get(&ok_key), Some(ok_path.clone()));

    // 未尝试尺寸仍可由自动派生补一次；已有成功条目与终态保持不变。
    let fresh_key = (source, 2048u32);
    assert!(cache.request_derived_thumb_auto(&fresh_key, 0, &bg));
    assert!(cache.pending_or_queued(&fresh_key));
    assert_eq!(cache.get(&ok_key), Some(ok_path.clone()));
    assert!(cache.failed(&failed_key));
    assert!(cache.canceled(&canceled_key));

    // 显式云朵 / 失败重试仍允许恢复失败尺寸。
    assert!(cache.request_derived_thumb(&failed_key, 0, &bg));
    assert!(!cache.failed(&failed_key), "显式重试才清除失败终态");
}

#[::core::prelude::v1::test]
fn visible_thumb_requests_keep_render_order_fifo_and_are_bounded() {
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
    // 预取先排入队尾，可见请求随后按渲染顺序排到可见段（不能倒序插队首）。
    cache.request(&(PathBuf::from("pre-0.png"), 512), 100, &bg, QuietThumbPriority::Prefetch);
    cache.request(&(PathBuf::from("pre-1.png"), 512), 101, &bg, QuietThumbPriority::Prefetch);
    for ix in 8..13usize {
        cache.request(
            &(PathBuf::from(format!("vis-{ix}.png")), 512),
            ix,
            &bg,
            QuietThumbPriority::Visible,
        );
    }
    let order: Vec<usize> = cache.queue.iter().map(|(_, _, ix)| *ix).collect();
    assert_eq!(order, vec![8, 9, 10, 11, 12, 100, 101]);
    let mut old_reverse = std::collections::VecDeque::new();
    for ix in 8..13usize {
        old_reverse.push_front(ix);
    }
    println!(
        "METRICS thumb_queue pending_slots={} new_order={order:?} old_push_front_order={:?} visible_cap={} queue_cap={}",
        QUIET_THUMB_INFLIGHT,
        old_reverse.into_iter().collect::<Vec<_>>(),
        QUIET_THUMB_VISIBLE_CAP,
        QUIET_THUMB_QUEUE_CAP
    );
    // 重复可见请求保持原顺序；队内预取被可见命中时移到可见段末尾，仍不越过先渲染的可见项。
    cache.request(&(PathBuf::from("vis-10.png"), 512), 10, &bg, QuietThumbPriority::Visible);
    cache.request(&(PathBuf::from("pre-0.png"), 512), 100, &bg, QuietThumbPriority::Visible);
    let order: Vec<usize> = cache.queue.iter().map(|(_, _, ix)| *ix).collect();
    assert_eq!(order, vec![8, 9, 10, 11, 12, 100, 101]);
    // 时间线按精确 flat 下标清理排队项（不误删可见/预取窗口内请求）。
    let allowed: HashSet<usize> = [9usize, 11, 100, QUIET_THUMB_PINNED].into_iter().collect();
    cache.retain_flat_indices(&allowed);
    let order: Vec<usize> = cache.queue.iter().map(|(_, _, ix)| *ix).collect();
    assert_eq!(order, vec![9, 11, 100]);

    // 可见队列有界：槽位占满后最多保留 QUIET_THUMB_VISIBLE_CAP 个可见排队项。
    let mut bounded = QuietThumbCache::new();
    for i in 0..QUIET_THUMB_INFLIGHT {
        bounded.request(
            &(PathBuf::from(format!("b{i}.png")), 512),
            i,
            &bg,
            QuietThumbPriority::Visible,
        );
    }
    for i in QUIET_THUMB_INFLIGHT..QUIET_THUMB_INFLIGHT + QUIET_THUMB_VISIBLE_CAP + 40 {
        bounded.request(
            &(PathBuf::from(format!("v{i}.png")), 512),
            i,
            &bg,
            QuietThumbPriority::Visible,
        );
    }
    assert_eq!(bounded.queue.len(), QUIET_THUMB_VISIBLE_CAP);
    let first = bounded.queue.front().map(|(_, _, ix)| *ix);
    assert_eq!(first, Some(QUIET_THUMB_INFLIGHT), "可见段队首是最先渲染的卡片");
    assert!(bounded.queue.len() <= QUIET_THUMB_QUEUE_CAP);
    // 手动预览/重试的固定请求即使可见队列已满也保留，并排到队首优先派发。
    bounded.request_pinned(&(PathBuf::from("pinned-over-cap.png"), 512), &bg);
    assert_eq!(
        bounded.queue.front().map(|(_, _, ix)| *ix),
        Some(QUIET_THUMB_PINNED)
    );
    assert_eq!(bounded.queue.len(), QUIET_THUMB_VISIBLE_CAP + 1);
}

#[::core::prelude::v1::test]
fn apple_placeholder_action_only_targets_apple_photos_and_distinguishes_states() {
    use super::apple_placeholder::{apple_placeholder_state, AppleLocalAction};
    use crate::state::quiet::ApplePreviewPhase;
    let apple = QuietImage {
        source_id: "A/L0/1".into(),
        ..image("apple-photo/1")
    };
    let video = QuietImage {
        is_video: true,
        source_id: "A/L0/2".into(),
        ..image("apple-photo/2")
    };
    let local = image(".assets/a.png");
    assert_eq!(
        apple_placeholder_state(
            &apple,
            true,
            true,
            true,
            true,
            Some(&ApplePreviewPhase::Loading),
            false, false, false),
        AppleLocalAction::None,
        "已有缩略图绝不覆盖占位或要求加载"
    );
    assert_eq!(
        apple_placeholder_state(&apple, false, true, false, false, None, false, false, false),
        AppleLocalAction::Cloud
    );
    assert_eq!(
        apple_placeholder_state(&apple, false, false, true, false, None, false, false, false),
        AppleLocalAction::Retry
    );
    assert_eq!(
        apple_placeholder_state(&apple, false, false, false, true, None, false, false, false),
        AppleLocalAction::RetryCanceled
    );
    assert_eq!(
        apple_placeholder_state(
            &apple,
            false,
            true,
            false,
            false,
            Some(&ApplePreviewPhase::Loading),
            false, false, false),
        AppleLocalAction::Loading,
        "预览加载中显示纯展示加载指示"
    );
    assert_eq!(
        apple_placeholder_state(
            &apple,
            false,
            false,
            false,
            false,
            Some(&ApplePreviewPhase::Ready(PathBuf::from("/tmp/small-not-ready.jpg"))),
            true, false, false),
        AppleLocalAction::Loading,
        "预览就绪后后台派生真实小图期间显示纯展示加载指示"
    );
    assert_eq!(
        apple_placeholder_state(
            &apple,
            false,
            false,
            false,
            false,
            Some(&ApplePreviewPhase::Ready(PathBuf::from("/tmp/preview.jpg"))),
            false, false, false),
        AppleLocalAction::None,
        "未派生小图的普通预览就绪不冒充可显示缩略图"
    );
    assert_eq!(
        apple_placeholder_state(
            &apple,
            false,
            false,
            true,
            false,
            Some(&ApplePreviewPhase::CloudOnly),
            false, false, false),
        AppleLocalAction::Cloud,
        "单张预览明确报告云端时显示云朵按钮"
    );
    assert_eq!(
        apple_placeholder_state(
            &apple,
            false,
            true,
            false,
            false,
            Some(&ApplePreviewPhase::Failed("timeout".into())),
            false, false, false),
        AppleLocalAction::Retry,
        "本地云端占位之上预览失败应给重试"
    );
    assert_eq!(
        apple_placeholder_state(
            &apple,
            false,
            true,
            false,
            false,
            Some(&ApplePreviewPhase::Canceled),
            false, false, false),
        AppleLocalAction::RetryCanceled
    );
    assert_eq!(
        apple_placeholder_state(&video, false, true, false, false, None, false, false, false),
        AppleLocalAction::None,
        "视频不进入单张图片预览入口"
    );
    assert_eq!(
        apple_placeholder_state(&local, false, true, false, false, None, false, false, false),
        AppleLocalAction::None,
        "普通本地图片保持既有行为"
    );
    // 本地缩略图排队/生成中显示加载；自动补图在途也显示加载，不把在途误标云端。
    assert_eq!(
        apple_placeholder_state(&apple, false, false, false, false, None, false, true, false),
        AppleLocalAction::Loading,
        "本地等待应显示加载指示"
    );
    assert_eq!(
        apple_placeholder_state(&apple, false, true, false, false, None, false, false, true),
        AppleLocalAction::Loading,
        "自动补图在途应显示加载而非云端按钮"
    );
    // 超时 / 普通失败只给重试，绝不伪装云端；只有明确 CloudOnly 才显示云端。
    assert_eq!(
        apple_placeholder_state(
            &apple,
            false,
            false,
            true,
            false,
            Some(&ApplePreviewPhase::Failed("等待照片读取超时".into())),
            false,
            false,
            false
        ),
        AppleLocalAction::Retry,
        "超时失败必须给重试而非云端"
    );
}

#[::core::prelude::v1::test]
fn cross_folder_filter_keeps_same_rel_items_distinct_by_source_and_root() {
    use crate::state::quiet_folder_filter::{QuietFilterItem, QuietFilterSaved};
    use crate::ui::quiet_gallery_view::QuietRepo;

    let mut state = quiet_state_for_test();
    state.root = Some(PathBuf::from("/root/a"));
    state.repos = vec![
        QuietRepo {
            id: "repo-a".into(),
            name: "A".into(),
            path: "/root/a".into(),
            color: None,
            kind: fullfold_core::config::settings::ExternalRepoKind::Folder,
            available: true,
        },
        QuietRepo {
            id: "repo-b".into(),
            name: "B".into(),
            path: "/root/b".into(),
            color: None,
            kind: fullfold_core::config::settings::ExternalRepoKind::Folder,
            available: true,
        },
    ];
    let key_a = "fes_a|shots/x.png".to_string();
    let key_b = "fes_b|shots/x.png".to_string();
    state.flat = Rc::new(vec![image("shots/x.png"), image("shots/x.png")]);
    state.folder_filter.saved = Some(QuietFilterSaved {
        flat: Rc::new(vec![image("shots/x.png")]),
        owners: Rc::new(HashMap::new()),
        selection: vec!["shots/x.png".into()],
        anchor_rel: Some("shots/x.png".into()),
        scroll_y: 420.0,
    });
    state.folder_filter.results_applied = true;
    state.folder_filter.items = vec![
        QuietFilterItem::new(
            "repo-a".into(),
            "fes_a".into(),
            PathBuf::from("/root/a"),
            "shots/x.png".into(),
        ),
        QuietFilterItem::new(
            "repo-b".into(),
            "fes_b".into(),
            PathBuf::from("/root/b"),
            "shots/x.png".into(),
        ),
    ];

    // 同名不同根：展示身份与来源根都按各自项解析，不串图。
    assert_eq!(state.item_key(0).as_deref(), Some(key_a.as_str()));
    assert_eq!(state.item_key(1).as_deref(), Some(key_b.as_str()));
    assert_ne!(state.item_key(0), state.item_key(1));
    assert_eq!(state.item_root(0).as_deref(), Some(Path::new("/root/a")));
    assert_eq!(state.item_root(1).as_deref(), Some(Path::new("/root/b")));
    assert_eq!(state.index_by_key(&key_b), Some(1));
    assert_eq!(state.index_by_key(&key_a), Some(0));
    let owner_b = state.item_owner(1).expect("second item owner");
    assert_eq!(owner_b.repo_id, "repo-b");
    assert_eq!(owner_b.root, PathBuf::from("/root/b"));
    assert_eq!(owner_b.kind, fullfold_core::config::settings::ExternalRepoKind::Folder);

    // 选择第二项（与第一项 rel 相同）时只命中第二项；过期键被收敛清除。
    state.selection = vec![key_b.clone(), "fes_old|shots/x.png".into()];
    assert_eq!(state.selected_indices(), vec![1]);
    assert_eq!(state.selected_single_index(), None);
    state.clamp_selection();
    assert_eq!(state.selection, vec![key_b.clone()]);
    assert_eq!(state.selected_single_index(), Some(1));

    // 清除筛选后身份回到原目录 rel 语义，原目录根仍来自活动仓库（恢复保存的选区与列表）。
    let saved = state.folder_filter.saved.take().unwrap();
    state.flat = saved.flat;
    state.selection = saved.selection;
    state.folder_filter.reset();
    assert_eq!(state.item_key(0).as_deref(), Some("shots/x.png"));
    assert_eq!(state.item_root(0).as_deref(), Some(Path::new("/root/a")));
    assert_eq!(state.selected_single_index(), Some(0));
}

#[::core::prelude::v1::test]
fn eagle_svg_grid_thumb_rechecks_final_read_boundary() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("Sample.library");
    let item_dir = root.join("images/ITEM0001.info");
    std::fs::create_dir_all(&item_dir).unwrap();
    std::fs::write(root.join("metadata.json"), r#"{"folders":[]}"#).unwrap();
    std::fs::write(
        item_dir.join("metadata.json"),
        r#"{"name":"logo","ext":"svg","folders":[],"isDeleted":false}"#,
    )
    .unwrap();
    let svg_path = item_dir.join("logo.svg");
    std::fs::write(&svg_path, b"<svg xmlns='http://www.w3.org/2000/svg'></svg>").unwrap();

    let mut cache = QuietThumbCache::new();
    let bg = crate::bg::Bg::start();
    let svg = image("images/ITEM0001.info/logo.svg");
    // 合法 Eagle SVG 原图经核心最终读取校验后返回规范化路径（Windows 剥离 verbatim 前缀）。
    let got = cache.thumb(&svg, 0, &root, &bg, 512, true);
    let expected = fullfold_core::quiet_gallery::strip_verbatim_path(
        &std::fs::canonicalize(&svg_path).unwrap(),
    );
    assert_eq!(got, Some(expected));

    // 载入后原图被替换成指向库外的符号链接：最终读取必须拒绝，绝不把链接目标交给网格。
    let outside = dir.path().join("outside.svg");
    std::fs::write(&outside, b"<svg/>").unwrap();
    std::fs::remove_file(&svg_path).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, &svg_path).unwrap();
    let key = (svg.thumb_source(&root), 512);
    cache.invalidate_paths(&std::collections::HashSet::from([key.0.clone()]));
    assert!(cache.thumb(&svg, 0, &root, &bg, 512, true).is_none());
    assert!(cache.failed(&key));
}

#[::core::prelude::v1::test]
fn eagle_brand_icon_is_transparent_line_art_with_current_color() {
    let svg = std::str::from_utf8(EAGLE_SVG).expect("Eagle 图标应为 UTF-8 SVG");
    assert!(svg.contains("viewBox=\"0 0 24 24\""));
    assert!(svg.contains("fill=\"none\""));
    assert!(svg.contains("stroke=\"currentColor\""));
    for forbidden in ["<rect", "<image", "<style", "gradient", "url(", "href=", "#"] {
        assert!(!svg.contains(forbidden), "透明线稿不得包含 {forbidden}");
    }
}

#[::core::prelude::v1::test]
fn large_viewport_visible_over_96_uses_fair_backlog_and_pre_evicts_stale_screen() {
    let bg = crate::bg::Bg::start();
    let mut cache = QuietThumbCache::new();
    // 占满 8 个后台槽位，避免真实后台缩略图结果影响纯队列顺序断言。
    for i in 0..QUIET_THUMB_INFLIGHT {
        cache.request(
            &(PathBuf::from(format!("/tmp/fullfold-big-busy-{i}.png")), 512),
            i,
            &bg,
            QuietThumbPriority::Visible,
        );
    }
    assert_eq!(cache.pending.len(), QUIET_THUMB_INFLIGHT);
    for ix in 100..250usize {
        cache.request(
            &(PathBuf::from(format!("v{ix}.png")), 512),
            ix,
            &bg,
            QuietThumbPriority::Visible,
        );
    }
    assert_eq!(cache.visible_queue_len(), QUIET_THUMB_VISIBLE_CAP);
    assert_eq!(cache.backlog_len(), 150 - QUIET_THUMB_VISIBLE_CAP);
    assert_eq!(
        cache.backlog_flat_ixs().first().copied(),
        Some(100 + QUIET_THUMB_VISIBLE_CAP)
    );
    assert_eq!(
        cache.queued_flat_ixs().first().copied(),
        Some(100),
        "可见队列仍按渲染顺序 FIFO"
    );

    // 一条后台结果回来：空出的可见槽按 FIFO 从后备队首补齐，旧可见项仍先派发。
    let busy0 = (PathBuf::from("/tmp/fullfold-big-busy-0.png"), 512u32);
    let generation = cache.generation();
    assert!(cache.accept_result(&busy0.0, busy0.1, generation));
    cache.pump(&bg);
    assert_eq!(
        cache.backlog_len(),
        150 - QUIET_THUMB_VISIBLE_CAP - 1,
        "每腾出一个槽位补一个公平等待项"
    );
    assert_eq!(
        cache.backlog_flat_ixs().first().copied(),
        Some(101 + QUIET_THUMB_VISIBLE_CAP)
    );
    assert!(cache.queued_flat_ixs().contains(&(100 + QUIET_THUMB_VISIBLE_CAP)));
    let next = (PathBuf::from("v100.png"), 512u32);
    assert!(
        cache.in_flight.contains_key(&next),
        "新可见仍先派发队首请求"
    );

    // 快速换屏：保留的旧队列/等待项全部淘汰，新可见超过 96 仍被接收而不是丢弃。
    cache.cancel_outside(500, 650);
    assert!(cache.queue.iter().all(|(_, _, ix)| *ix >= 500));
    assert!(cache.visible_backlog.is_empty());
    for ix in 500..650usize {
        cache.request(
            &(PathBuf::from(format!("v{ix}.png")), 512),
            ix,
            &bg,
            QuietThumbPriority::Visible,
        );
    }
    assert_eq!(cache.visible_queue_len(), QUIET_THUMB_VISIBLE_CAP);
    assert_eq!(cache.backlog_len(), 150 - QUIET_THUMB_VISIBLE_CAP);
    assert!(
        cache
            .queued_flat_ixs()
            .iter()
            .all(|ix| (500..500 + QUIET_THUMB_VISIBLE_CAP).contains(ix)),
        "新屏队列不得混入旧屏过期项"
    );
    assert_eq!(
        cache.backlog_flat_ixs().first().copied(),
        Some(500 + QUIET_THUMB_VISIBLE_CAP)
    );

    // 预取排在全部可见项之后，不抢占 >96 的可见补齐顺序。
    cache.request(
        &(PathBuf::from("prefetch.png"), 512),
        700,
        &bg,
        QuietThumbPriority::Prefetch,
    );
    let queue_ixs = cache.queued_flat_ixs();
    assert_eq!(queue_ixs.last().copied(), Some(700));
    assert_eq!(
        cache.backlog_len(),
        150 - QUIET_THUMB_VISIBLE_CAP,
        "预取不进可见后备队列"
    );
}

#[::core::prelude::v1::test]
fn apple_cloud_pill_copy_matches_design_scenes() {
    use super::apple_placeholder::{
        AppleLocalAction, ApplePillIcon, ApplePillSurface, apple_pill_interactive,
        apple_pill_spec,
    };
    // 可点动作映射：只有云端与两种重试可点（走真实单张加载）；加载中纯展示。
    for action in [
        AppleLocalAction::Cloud,
        AppleLocalAction::Retry,
        AppleLocalAction::RetryCanceled,
    ] {
        assert!(apple_pill_interactive(action), "应可点：{action:?}");
    }
    for action in [AppleLocalAction::None, AppleLocalAction::Loading] {
        assert!(!apple_pill_interactive(action), "应仅展示：{action:?}");
    }
    assert_eq!(apple_pill_spec(AppleLocalAction::None, ApplePillSurface::Card), None);
    // #71 网格云端：仅云朵图标；加载中 refresh-cw + 加载中。
    assert_eq!(
        apple_pill_spec(AppleLocalAction::Cloud, ApplePillSurface::Card),
        Some((ApplePillIcon::Cloud, None))
    );
    assert_eq!(
        apple_pill_spec(AppleLocalAction::Loading, ApplePillSurface::Card),
        Some((ApplePillIcon::Refresh, Some("加载中")))
    );
    // #74 网格失败：cloud-off + 重试（系统取消同失败视觉，真实状态机仍保留区分）。
    assert_eq!(
        apple_pill_spec(AppleLocalAction::Retry, ApplePillSurface::Card),
        Some((ApplePillIcon::CloudOff, Some("重试")))
    );
    assert_eq!(
        apple_pill_spec(AppleLocalAction::RetryCanceled, ApplePillSurface::Card),
        Some((ApplePillIcon::CloudOff, Some("重试")))
    );
    // 信息栏：加载这一张 / 加载中 / 未能加载 · 重试。
    assert_eq!(
        apple_pill_spec(AppleLocalAction::Cloud, ApplePillSurface::Info),
        Some((ApplePillIcon::Cloud, Some("加载这一张")))
    );
    assert_eq!(
        apple_pill_spec(AppleLocalAction::Loading, ApplePillSurface::Info),
        Some((ApplePillIcon::Cloud, Some("加载中")))
    );
    assert_eq!(
        apple_pill_spec(AppleLocalAction::Retry, ApplePillSurface::Info),
        Some((ApplePillIcon::CloudOff, Some("未能加载 · 重试")))
    );
    // 32px 列表行：纯图标。
    assert_eq!(
        apple_pill_spec(AppleLocalAction::Cloud, ApplePillSurface::Row),
        Some((ApplePillIcon::Cloud, None))
    );
    assert_eq!(
        apple_pill_spec(AppleLocalAction::Retry, ApplePillSurface::Row),
        Some((ApplePillIcon::CloudOff, None))
    );
    // 新文案都在双语词典里；旧键仍保留（兼容既有回归）。
    for key in [
        "加载这一张",
        "加载中",
        "未能加载 · 重试",
        "仅显示获准访问的照片。",
        "管理权限",
        "省流量",
        "自动加载",
        "重试",
    ] {
        assert!(crate::i18n::has_key(key), "双语词典缺少：{key}");
    }
}

#[::core::prelude::v1::test]
fn apple_failed_and_canceled_card_states_use_cloud_off_retry_pill() {
    use super::apple_placeholder::{
        AppleLocalAction, ApplePillIcon, ApplePillSurface, apple_pill_spec, apple_placeholder_state,
    };
    let apple = QuietImage {
        source_id: "A/L0/9".into(),
        ..image("apple-photo/9")
    };
    // 本地单张失败（无云端占位）→ 重试动作 → 网格 cloud-off + 重试，信息栏 cloud-off + 未能加载 · 重试。
    let failed = apple_placeholder_state(&apple, false, false, true, false, None, false, false, false);
    assert_eq!(failed, AppleLocalAction::Retry);
    assert_eq!(
        apple_pill_spec(failed, ApplePillSurface::Card),
        Some((ApplePillIcon::CloudOff, Some("重试")))
    );
    assert_eq!(
        apple_pill_spec(failed, ApplePillSurface::Info),
        Some((ApplePillIcon::CloudOff, Some("未能加载 · 重试")))
    );
    // 系统取消同样走 cloud-off + 重试外观（状态机仍保留取消分类，可由真实重试入口显式重发）。
    let canceled = apple_placeholder_state(&apple, false, false, false, true, None, false, false, false);
    assert_eq!(canceled, AppleLocalAction::RetryCanceled);
    assert_eq!(
        apple_pill_spec(canceled, ApplePillSurface::Card),
        Some((ApplePillIcon::CloudOff, Some("重试")))
    );
    // 普通云端未缓存图（无失败）仍只显示云朵 / 加载这一张，不与失败混淆。
    let cloud = apple_placeholder_state(&apple, false, true, false, false, None, false, false, false);
    assert_eq!(cloud, AppleLocalAction::Cloud);
    assert_eq!(
        apple_pill_spec(cloud, ApplePillSurface::Card),
        Some((ApplePillIcon::Cloud, None))
    );
    assert_eq!(
        apple_pill_spec(cloud, ApplePillSurface::Info),
        Some((ApplePillIcon::Cloud, Some("加载这一张")))
    );
}

#[::core::prelude::v1::test]
fn apple_limited_access_hint_follows_real_limited_permission_only() {
    use crate::ui::quiet_gallery_view::apple_limited_hint_visible;
    use fullfold_core::apple_photos::PhotoPermission;
    assert!(apple_limited_hint_visible(true, PhotoPermission::Limited));
    for permission in [
        PhotoPermission::NotDetermined,
        PhotoPermission::Restricted,
        PhotoPermission::Denied,
        PhotoPermission::Authorized,
    ] {
        assert!(
            !apple_limited_hint_visible(true, permission),
            "非 Limited 权限不得显示部分访问提示：{permission:?}"
        );
    }
    // 非 iCloud 照片源即使处于 Limited 也不显示该提示。
    assert!(!apple_limited_hint_visible(false, PhotoPermission::Limited));
}

#[::core::prelude::v1::test]
fn apple_cloud_backdrop_uses_only_cached_thumb_never_original() {
    let mut cache = QuietThumbCache::new();
    let source = PathBuf::from("apple-photo://A/L0/007");
    assert!(cache.cached_thumb_for_source(&source).is_none());
    cache.insert((source.clone(), 256), PathBuf::from("cache/256.jpg"));
    cache.insert((source.clone(), 512), PathBuf::from("cache/512.jpg"));
    cache.insert(
        (PathBuf::from("apple-photo://A/L0/008"), 128),
        PathBuf::from("cache/other.jpg"),
    );
    assert_eq!(
        cache.cached_thumb_for_source(&source),
        Some(PathBuf::from("cache/256.jpg"))
    );
    cache.mark_cloud((source.clone(), 512));
    assert_eq!(
        cache.cached_thumb_for_source(&source),
        Some(PathBuf::from("cache/256.jpg")),
        "云端占位只可铺本地已缓存缩略图，绝不直连原图"
    );
}

#[::core::prelude::v1::test]
fn apple_cloud_backdrop_radius_matches_normal_thumbnails() {
    use super::apple_placeholder::{ApplePillSurface, apple_backdrop_radius};
    use crate::palette::{RADIUS_CARD, inner_border_radius};
    // 网格：未选中与普通缩略图 inner_border_radius(12, 1)；选中态容器 8 → 底图 8。
    assert_eq!(
        apple_backdrop_radius(ApplePillSurface::Card, false),
        inner_border_radius(RADIUS_CARD, 1.0)
    );
    assert_eq!(apple_backdrop_radius(ApplePillSurface::Card, true), 8.0);
    // 32px 列表行：普通缩略图 rounded(5)。
    assert_eq!(apple_backdrop_radius(ApplePillSurface::Row, false), 5.0);
    // 信息栏预览：普通缩略图 inner_border_radius(RADIUS_CARD, 1.0)。
    assert_eq!(
        apple_backdrop_radius(ApplePillSurface::Info, false),
        inner_border_radius(RADIUS_CARD, 1.0)
    );
}

#[::core::prelude::v1::test]
fn apple_header_owns_single_toolbar_without_global_overlay() {
    use super::gallery::quiet_global_toolbar_visible;
    // iCloud 照片只渲染自身单行顶栏：绝不再叠加绝对定位的全局悬浮工具栏吞掉点击。
    assert!(!quiet_global_toolbar_visible(true));
    // 其它外部只读仓库仍复用全局悬浮工具栏。
    assert!(quiet_global_toolbar_visible(false));
}

#[::core::prelude::v1::test]
fn offline_banner_leaves_top_safe_and_retry_refreshes_repo() {
    // 缺陷 E：横幅原 .mt(16) 落在 52px 悬浮工具栏下，重连按钮被拦截点击。
    let src = include_str!("../../src/ui/quiet_gallery/gallery.rs");
    let banner = src
        .split_once("if let Some(notice) = self.quiet.offline_notice.clone()")
        .expect("offline banner")
        .1
        .split_once("let batch_visible")
        .expect("offline banner end")
        .0;
    assert!(
        banner.contains(".mt(px(TOP_SAFE_H))"),
        "离线横幅必须让出顶部安全区 TOP_SAFE_H，重连按钮才不被悬浮工具栏遮挡"
    );
    assert!(!banner.contains(".mt(px(16.))"), "不得退回被工具栏遮挡的旧顶距");
    assert!(banner.contains("quiet.thumbs.clear_cloud()"));
    assert!(banner.contains("request_quiet_repo_refresh(&id)"));
}
