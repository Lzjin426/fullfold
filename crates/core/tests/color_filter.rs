//! 主色筛选与后台重算回归：感知色空间分类、白底截图 / 流程图 / 黑白照不误命中、
//! 中性色语义、清除筛选恢复全量，以及旧版本条目后台分批重算。

use std::fs;
use std::io::Cursor;

use fullfold_core::{
    Backend, Filter, Fullfold, ImportSource, ItemId, Page, Sort,
};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

const CHROMATIC_PRESETS: [(&str, &str); 9] = [
    ("red", "#E5484D"),
    ("orange", "#F76B15"),
    ("yellow", "#E5B516"),
    ("green", "#26A66C"),
    ("cyan", "#12A8C4"),
    ("blue", "#2563EB"),
    ("purple", "#8B5CF6"),
    ("pink", "#E94898"),
    ("brown", "#8D491F"),
];

fn encode_png(image: DynamicImage) -> Vec<u8> {
    let mut out = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .expect("encode png");
    out
}

fn solid(rgb: [u8; 3]) -> Vec<u8> {
    encode_png(DynamicImage::ImageRgba8(RgbaImage::from_pixel(
        80,
        80,
        Rgba([rgb[0], rgb[1], rgb[2], 255]),
    )))
}

fn fill_rect(image: &mut RgbaImage, x0: u32, y0: u32, x1: u32, y1: u32, rgba: [u8; 4]) {
    for y in y0..y1.min(image.height()) {
        for x in x0..x1.min(image.width()) {
            image.put_pixel(x, y, Rgba(rgba));
        }
    }
}

/// 白底文字截图：白底 + 多行细黑字块与浅灰分隔线。
fn white_text_screenshot() -> Vec<u8> {
    let mut canvas = RgbaImage::from_pixel(240, 160, Rgba([250, 250, 250, 255]));
    for line in 0..12u32 {
        let y = 10 + line * 12;
        for x in 16..(200 - (line % 5) * 18) {
            if (x / 5) % 3 != 0 {
                fill_rect(&mut canvas, x, y, x + 2, y + 2, [24, 24, 26, 255]);
            }
        }
    }
    encode_png(DynamicImage::ImageRgba8(canvas))
}

/// 白底流程图：白底黑线 + 九个小彩色框（绿 / 蓝 / 橙，合计约 10% 面积）。
fn white_flowchart() -> Vec<u8> {
    let mut canvas = RgbaImage::from_pixel(320, 220, Rgba([252, 252, 252, 255]));
    let colors = [
        [38, 166, 108, 255],
        [37, 99, 235, 255],
        [245, 107, 21, 255],
    ];
    for row in 0..3u32 {
        let y = 20 + row * 64;
        for col in 0..3u32 {
            let x = 24 + col * 96;
            let color = colors[((row + col) as usize) % colors.len()];
            fill_rect(&mut canvas, x, y, x + 34, y + 22, color);
            fill_rect(&mut canvas, x + 6, y + 6, x + 28, y + 8, [20, 20, 20, 255]);
        }
    }
    encode_png(DynamicImage::ImageRgba8(canvas))
}

/// 黑白照：无彩色灰度渐变与轻微噪点。
fn black_and_white_photo() -> Vec<u8> {
    let mut canvas = RgbaImage::from_pixel(180, 120, Rgba([0, 0, 0, 255]));
    for y in 0..120u32 {
        for x in 0..180u32 {
            let wave = ((x as f32 / 180.0) * std::f32::consts::PI).sin();
            let base = (y as f32 / 120.0 * 200.0 + wave * 40.0).clamp(0.0, 255.0);
            let v = (base + ((x * 7 + y * 13) % 5) as f32 - 2.0).clamp(0.0, 255.0) as u8;
            canvas.put_pixel(x, y, Rgba([v, v, v, 255]));
        }
    }
    encode_png(DynamicImage::ImageRgba8(canvas))
}

fn import(backend: &Fullfold, filename: &str, bytes: Vec<u8>) -> ItemId {
    let report = backend
        .import(
            vec![ImportSource::Bytes {
                bytes,
                filename: filename.to_string(),
            }],
            &mut |_| {},
        )
        .expect("import image");
    assert_eq!(report.imported, 1, "导入 {filename} 失败：{report:?}");
    report.imported_ids[0].clone()
}

fn query(backend: &Fullfold, filter: Filter) -> Page {
    backend
        .query(&filter, Sort::AddedDesc, 0, 500)
        .expect("query")
}

fn color_ids(backend: &Fullfold, hex: &str) -> Vec<ItemId> {
    query(
        backend,
        Filter {
            colors: vec![hex.to_string()],
            ..Default::default()
        },
    )
    .items
    .into_iter()
    .map(|item| item.id)
    .collect()
}

fn item_dir(backend: &Fullfold, id: &ItemId) -> std::path::PathBuf {
    let original = backend.original_path(id).expect("original path");
    original
        .parent()
        .and_then(|files| files.parent())
        .expect("item dir")
        .to_path_buf()
}

fn rewrite_item_json(
    backend: &Fullfold,
    id: &ItemId,
    adjust: impl FnOnce(&mut serde_json::Value),
) {
    let path = item_dir(backend, id).join("item.json");
    let mut value: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).expect("read item.json")).expect("parse item.json");
    adjust(&mut value);
    fs::write(&path, serde_json::to_vec(&value).expect("serialize item.json")).expect("write item.json");
}

struct Samples {
    ids: std::collections::HashMap<&'static str, ItemId>,
}

fn seed_samples(backend: &Fullfold) -> Samples {
    let mut ids = std::collections::HashMap::new();
    let solids = [
        ("red", [229, 72, 77]),
        ("orange", [247, 107, 25]),
        ("yellow", [229, 181, 22]),
        ("green", [38, 166, 108]),
        ("cyan", [18, 168, 196]),
        ("blue", [37, 99, 235]),
        ("purple", [139, 92, 246]),
        ("pink", [232, 72, 152]),
        ("brown", [141, 73, 31]),
    ];
    for (name, rgb) in solids {
        ids.insert(name, import(backend, &format!("{name}.png"), solid(rgb)));
    }
    ids.insert(
        "screenshot",
        import(backend, "screenshot.png", white_text_screenshot()),
    );
    ids.insert(
        "flowchart",
        import(backend, "flowchart.png", white_flowchart()),
    );
    ids.insert("bw", import(backend, "bw.png", black_and_white_photo()));
    ids.insert("gray", import(backend, "gray.png", solid([128, 128, 128])));
    Samples { ids }
}

#[test]
fn chromatic_filters_never_hit_white_screenshots_flowcharts_or_bw_photos() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let samples = seed_samples(&backend);
    let neutral_noise = [
        &samples.ids["screenshot"],
        &samples.ids["flowchart"],
        &samples.ids["bw"],
        &samples.ids["gray"],
    ];

    for (name, hex) in CHROMATIC_PRESETS {
        let hits = color_ids(&backend, hex);
        assert!(
            hits.contains(&samples.ids[name]),
            "{name} 纯色图应命中 {hex}：{hits:?}"
        );
        for neutral in neutral_noise {
            assert!(
                !hits.contains(neutral),
                "{name}（{hex}）误命中无彩色样本 {neutral}：{hits:?}"
            );
        }
    }

    // 橙 / 棕同属暖色色相区，但必须按明度分开，不能互相命中。
    let orange_hits = color_ids(&backend, "#F76B15");
    let brown_hits = color_ids(&backend, "#8D491F");
    assert!(orange_hits.contains(&samples.ids["orange"]));
    assert!(!orange_hits.contains(&samples.ids["brown"]));
    assert!(brown_hits.contains(&samples.ids["brown"]));
    assert!(!brown_hits.contains(&samples.ids["orange"]));

    // 红 / 粉色相不同，同样不得串命中。
    let red_hits = color_ids(&backend, "#E5484D");
    assert!(red_hits.contains(&samples.ids["red"]));
    assert!(!red_hits.contains(&samples.ids["pink"]));
    let pink_hits = color_ids(&backend, "#E94898");
    assert!(pink_hits.contains(&samples.ids["pink"]));
    assert!(!pink_hits.contains(&samples.ids["red"]));
}

#[test]
fn neutral_queries_distinguish_white_gray_and_black_semantics() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let samples = seed_samples(&backend);
    let ids = &samples.ids;

    let white = color_ids(&backend, "#F5F5F5");
    assert!(white.contains(&ids["screenshot"]), "白底截图应命中白色：{white:?}");
    assert!(white.contains(&ids["flowchart"]), "白底流程图应命中白色：{white:?}");
    assert!(!white.contains(&ids["green"]), "有彩色图不应命中白色：{white:?}");
    assert!(!white.contains(&ids["gray"]), "中灰底图不应命中白色：{white:?}");

    let gray = color_ids(&backend, "#737378");
    assert!(gray.contains(&ids["bw"]), "黑白照应命中灰色：{gray:?}");
    assert!(gray.contains(&ids["gray"]), "灰底图应命中灰色：{gray:?}");
    assert!(
        !gray.contains(&ids["screenshot"]),
        "白底文字截图不应因抗锯齿灰边命中灰色：{gray:?}"
    );
    for (name, _) in CHROMATIC_PRESETS {
        assert!(
            !gray.contains(&ids[name]),
            "纯有彩色图 {name} 不应命中灰色：{gray:?}"
        );
    }

    let black = color_ids(&backend, "#1C1C1E");
    assert!(!black.contains(&ids["screenshot"]), "白底截图不应命中黑色：{black:?}");
    assert!(!black.contains(&ids["green"]), "绿色图不应命中黑色：{black:?}");
}

#[test]
fn multiple_colors_or_match_and_clearing_filter_restores_all() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let samples = seed_samples(&backend);
    let ids = &samples.ids;

    let hits = color_ids_multi(&backend, &["#26A66C", "#2563EB"]);
    assert!(hits.contains(&ids["green"]));
    assert!(hits.contains(&ids["blue"]));
    assert!(!hits.contains(&ids["orange"]));
    assert!(!hits.contains(&ids["screenshot"]));

    let all = query(&backend, Filter::default());
    assert_eq!(all.total, 13, "清除颜色筛选必须恢复全量：{}", all.total);
    let cleared = query(
        &backend,
        Filter {
            colors: Vec::new(),
            ..Default::default()
        },
    );
    assert_eq!(cleared.total, all.total, "空颜色条件等价于不筛选");
}

fn color_ids_multi(backend: &Fullfold, colors: &[&str]) -> Vec<ItemId> {
    query(
        backend,
        Filter {
            colors: colors.iter().map(|c| c.to_string()).collect(),
            ..Default::default()
        },
    )
    .items
    .into_iter()
    .map(|item| item.id)
    .collect()
}

#[test]
fn legacy_palette_version_is_backfilled_in_bounded_steps_and_fixes_filtering() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let samples = seed_samples(&backend);
    let ids = &samples.ids;

    // 新入库条目应带当前主色版本标记。
    let fresh_json: serde_json::Value =
        serde_json::from_slice(&fs::read(item_dir(&backend, &ids["green"]).join("item.json")).unwrap())
            .unwrap();
    assert_eq!(fresh_json["palette_version"].as_u64(), Some(2));

    // 模拟升级前旧算法留下的错误主色：绿图记成红色，白底截图记成绿色，灰图记成蓝色。
    let poison = |id: &ItemId, palette: &[&str]| {
        let palette: Vec<String> = palette.iter().map(|c| c.to_string()).collect();
        rewrite_item_json(&backend, id, move |value| {
            value["palette"] = serde_json::json!(palette);
            value["palette_version"] = serde_json::json!(0);
        });
    };
    poison(&ids["green"], &["#E5484D"]);
    poison(&ids["screenshot"], &["#26A66C"]);
    poison(&ids["gray"], &["#2563EB"]);
    // 删掉灰图原件：回填必须也能标记版本并清空色板，不能无限重试。
    let gray_dir = item_dir(&backend, &ids["gray"]);
    let gray_original = backend.original_path(&ids["gray"]).unwrap();
    fs::remove_file(&gray_original).unwrap();

    backend.rescan(&mut |_| {}).unwrap();
    assert!(
        color_ids(&backend, "#26A66C").contains(&ids["screenshot"]),
        "旧版本色板在后台重算前仍按旧索引命中"
    );
    assert!(!color_ids(&backend, "#26A66C").contains(&ids["green"]));

    // 每批只处理 limit 条：3 条旧版本，单步最多 1 条。
    assert_eq!(backend.backfill_palette_step(1).unwrap(), 1);
    assert_eq!(backend.backfill_palette_step(1).unwrap(), 1);
    assert_eq!(backend.backfill_palette_step(1).unwrap(), 1);
    assert_eq!(backend.backfill_palette_step(8).unwrap(), 0, "完成后不得重复扫描");

    // 修正后的筛选结果：绿色命中绿图、不再命中截图；红色不再命中绿图；蓝色不命中灰图。
    let green_hits = color_ids(&backend, "#26A66C");
    assert!(green_hits.contains(&ids["green"]));
    assert!(!green_hits.contains(&ids["screenshot"]));
    assert!(!color_ids(&backend, "#E5484D").contains(&ids["green"]));
    assert!(!color_ids(&backend, "#2563EB").contains(&ids["gray"]));

    for (id, dir) in [
        (&ids["green"], item_dir(&backend, &ids["green"])),
        (&ids["screenshot"], item_dir(&backend, &ids["screenshot"])),
        (&ids["gray"], gray_dir.clone()),
    ] {
        let json: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join("item.json")).unwrap()).unwrap();
        assert_eq!(
            json["palette_version"].as_u64(),
            Some(2),
            "条目 {id} 必须写回当前主色版本"
        );
    }
    let gray_json: serde_json::Value =
        serde_json::from_slice(&fs::read(gray_dir.join("item.json")).unwrap()).unwrap();
    assert!(
        gray_json["palette"].as_array().is_some_and(|colors| colors.is_empty()),
        "原件缺失的条目应清空旧色板而不是保留错误颜色"
    );
    assert!(color_ids(&backend, "#737378").contains(&ids["bw"]), "其它条目不受回填影响");
}


/// 大尺寸随机图让旧实现「写锁外解码」窗口足够长，主线程可稳定插入移入回收站。
fn large_noisy_png() -> Vec<u8> {
    let mut image = RgbaImage::new(900, 900);
    for (index, pixel) in image.pixels_mut().enumerate() {
        let v = ((index.wrapping_mul(2_654_435_761)) >> 24) as u8;
        *pixel = Rgba([v, v.wrapping_mul(3), v.wrapping_mul(7), 255]);
    }
    encode_png(DynamicImage::ImageRgba8(image))
}

#[test]
fn db_json_version_divergence_syncs_db_and_converges_without_clearing_json_palette() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let id = import(&backend, "green.png", solid([38, 166, 108]));

    // 先造出 DB 与 item.json 都停在旧版本的状态。
    rewrite_item_json(&backend, &id, |value| {
        value["palette"] = serde_json::json!(["#E5484D"]);
        value["palette_version"] = serde_json::json!(0);
    });
    backend.rescan(&mut |_| {}).unwrap();

    // 仅把真相源 item.json 升到当前版本并写入有效色板（模拟外部恢复/迁移后 DB 落后），
    // 同时删除原件：若按旧逻辑重算会把有效条目误清空。
    rewrite_item_json(&backend, &id, |value| {
        value["palette"] = serde_json::json!(["#26A66C"]);
        value["palette_version"] = serde_json::json!(2);
    });
    let original = backend.original_path(&id).unwrap();
    let dir = item_dir(&backend, &id);
    fs::remove_file(&original).unwrap();

    // 版本背离的条目在本次回填中同步派生索引并计入处理数，下一批必须立刻收敛为 0。
    assert_eq!(backend.backfill_palette_step(8).unwrap(), 1);
    assert_eq!(
        backend.backfill_palette_step(8).unwrap(),
        0,
        "DB 与 JSON 版本背离同步后必须收敛，不得每批空转"
    );
    assert!(
        color_ids(&backend, "#26A66C").contains(&id),
        "应以 item.json 的有效色板同步派生颜色表，而不是清空"
    );
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(dir.join("item.json")).unwrap()).unwrap();
    assert_eq!(json["palette_version"].as_u64(), Some(2));
    assert_eq!(json["palette"], serde_json::json!(["#26A66C"]));
}

#[test]
fn palette_backfill_serializes_with_concurrent_trash_and_never_corrupts_moved_item() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = std::sync::Arc::new(Fullfold::open(tmp.path().join("lib")).unwrap());
    let id = import(&backend, "noisy.png", large_noisy_png());
    rewrite_item_json(&backend, &id, |value| {
        value["palette"] = serde_json::json!(["#000000"]);
        value["palette_version"] = serde_json::json!(0);
    });
    backend.rescan(&mut |_| {}).unwrap();
    let canonical_dir = item_dir(&backend, &id);

    let worker = {
        let backend = backend.clone();
        std::thread::spawn(move || backend.backfill_palette_step(8))
    };
    // 让回填线程先进入定位/读取/解码，再并发移入回收站。
    std::thread::sleep(std::time::Duration::from_millis(12));
    backend.trash(&[id.clone()]).unwrap();
    let _ = worker.join().unwrap().expect("回填线程不应报错");

    // 回填结束后必须收敛；无论回填先于还是晚于移入回收站，回收站里的 item.json
    // 都必须是当前版本且保留有效色板，不能被误标为不可用或停留在旧版本。
    assert_eq!(backend.backfill_palette_step(8).unwrap(), 0);
    let trash_dir = fullfold_core::meta_dir(backend.root()).join("trash").join(&id);
    assert!(trash_dir.join("item.json").is_file(), "条目应位于回收站");
    assert!(
        !canonical_dir.join("item.json").is_file(),
        "移入回收站后规范目录不应残留 item.json"
    );
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(trash_dir.join("item.json")).unwrap()).unwrap();
    assert_eq!(json["palette_version"].as_u64(), Some(2));
    assert!(
        json["palette"].as_array().is_some_and(|colors| !colors.is_empty()),
        "回收站条目应保留有效主色，不能被并发回填误清"
    );
}
