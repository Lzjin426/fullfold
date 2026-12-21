use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use fullfold_core::{Backend, CoreError, Filter, FolderId, ImportSource, ItemId, Patch, Sort, Fullfold};

fn filter() -> Filter {
    Filter::default()
}

fn png(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            pixels.extend_from_slice(&pixel(x, y));
        }
    }
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&pixels, width, height, ExtendedColorType::Rgba8)
        .expect("编码 PNG");
    bytes
}

fn write_file(dir: &Path, name: &str, bytes: &[u8]) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, bytes).unwrap();
    path
}

fn item_dirs(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for year in fs::read_dir(root).unwrap().flatten() {
        if !year.file_type().unwrap().is_dir() {
            continue;
        }
        let name = year.file_name();
        if !name.to_string_lossy().chars().all(|c| c.is_ascii_digit()) {
            continue;
        }
        for month in fs::read_dir(year.path()).unwrap().flatten() {
            if !month.file_type().unwrap().is_dir() {
                continue;
            }
            for item in fs::read_dir(month.path()).unwrap().flatten() {
                if item.file_name().to_string_lossy().starts_with("cap_")
                    && item.path().join("item.json").is_file()
                {
                    out.push(item.path());
                }
            }
        }
    }
    out.sort();
    out
}

fn all_ids(backend: &Fullfold) -> Vec<ItemId> {
    backend
        .query(&filter(), Sort::TitleAsc, 0, 1000)
        .unwrap()
        .items
        .into_iter()
        .map(|item| item.id)
        .collect()
}

fn dir_of(root: &Path, id: &str) -> PathBuf {
    item_dirs(root)
        .into_iter()
        .find(|dir| {
            let json: serde_json::Value =
                serde_json::from_slice(&fs::read(dir.join("item.json")).unwrap()).unwrap();
            json["id"] == serde_json::json!(id)
        })
        .unwrap_or_else(|| panic!("找不到条目目录 {id}"))
}

fn id_by_title(backend: &Fullfold, title: &str) -> ItemId {
    backend
        .query(&filter(), Sort::TitleAsc, 0, 1000)
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.title == title)
        .unwrap_or_else(|| panic!("找不到标题 {title}"))
        .id
}

#[test]
fn import_query_patch_trash_persist() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let sources = tmp.path().join("sources");
    let red = write_file(&sources, "red.png", &png(40, 30, |_, _| [255, 0, 0, 255]));
    let stripes = write_file(
        &sources,
        "stripes.png",
        &png(64, 64, |x, _| {
            const COLORS: [[u8; 4]; 8] = [
                [255, 0, 0, 255],
                [255, 128, 0, 255],
                [255, 255, 0, 255],
                [0, 180, 0, 255],
                [0, 220, 220, 255],
                [0, 0, 255, 255],
                [128, 0, 200, 255],
                [255, 255, 255, 255],
            ];
            COLORS[(x / 8) as usize]
        }),
    );
    let blue = write_file(&sources, "blue.png", &png(10, 10, |_, _| [0, 0, 255, 255]));

    let backend = Fullfold::open(&library).unwrap();
    assert_eq!(backend.info().root, library);
    assert!(backend.info().id.starts_with("lib_"));
    assert!(library.join(".fullfold/library.json").is_file());
    assert!(library.join(".fullfold/cache/thumbs").is_dir());
    assert!(library.join(".fullfold/trash").is_dir());

    let mut progress = Vec::new();
    let report = backend
        .import(
            vec![ImportSource::Paths(vec![
                red.clone(),
                stripes.clone(),
                blue.clone(),
                red.clone(),
            ])],
            &mut |p| progress.push(p.done),
        )
        .unwrap();
    assert_eq!(report.imported, 3);
    assert_eq!(report.duplicates, 1);
    assert!(report.failed.is_empty());
    assert_eq!(progress, vec![1, 2, 3, 4]);

    // 重复导入只记 duplicates，不新增条目。
    let report = backend
        .import(vec![ImportSource::Paths(vec![red.clone()])], &mut |_| {})
        .unwrap();
    assert_eq!(report.imported, 0);
    assert_eq!(report.duplicates, 1);

    let dirs = item_dirs(&library);
    assert_eq!(dirs.len(), 3, "每条应有一个 cap_* 目录");
    for dir in &dirs {
        let name = dir.file_name().unwrap().to_string_lossy().to_string();
        assert!(name.starts_with("cap_"));
        assert_eq!(name.len(), 30, "cap_ + 26 位 ULID");
        assert!(dir.join("item.json").is_file());
        assert!(dir.join("files").is_dir());
        let json: serde_json::Value =
            serde_json::from_slice(&fs::read(dir.join("item.json")).unwrap()).unwrap();
        assert_eq!(json["schema_version"], 1);
        assert!(json["added_at"].as_str().unwrap().ends_with('Z'));
        assert_eq!(json["sha256"].as_str().unwrap().len(), 64);
        assert!(
            !fs::read_dir(dir)
                .unwrap()
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().ends_with(".tmp")),
            "不应留下临时文件"
        );
    }

    let counts = backend.counts().unwrap();
    assert_eq!(counts.all, 3);
    assert_eq!(counts.uncategorized, 3);
    assert_eq!(counts.untagged, 3);
    assert_eq!(counts.trashed, 0);

    let page = backend.query(&filter(), Sort::AddedDesc, 0, 2).unwrap();
    assert_eq!(page.total, 3);
    assert_eq!(page.items.len(), 2);
    let page = backend.query(&filter(), Sort::AddedDesc, 2, 2).unwrap();
    assert_eq!(page.items.len(), 1);

    let red_id = id_by_title(&backend, "red");
    let stripes_id = id_by_title(&backend, "stripes");
    let blue_id = id_by_title(&backend, "blue");

    // 新 OKLab 主色算法：纯白占 12.5%，低于中性色带最低占比 18%，被过滤掉；
    // 其余 7 个有彩色条纹各自保留，结果稳定且纯白不进入主色板。
    let stripes_item = backend.item(&stripes_id).unwrap();
    assert_eq!(
        stripes_item.palette.len(),
        7,
        "八色条纹中的纯白未达中性色带门槛，应保留 7 个有彩色"
    );
    assert!(
        !fullfold_core::color::palette_matches_query(&stripes_item.palette, "#FFFFFF"),
        "纯白不应进入主色板：{:?}",
        stripes_item.palette
    );
    for (name, query) in [
        ("红", "#E5484D"),
        ("橙", "#F76B15"),
        ("黄", "#E5B516"),
        ("绿", "#26A66C"),
        ("青", "#12A8C4"),
        ("蓝", "#2563EB"),
        ("紫", "#8B5CF6"),
    ] {
        assert!(
            fullfold_core::color::palette_matches_query(&stripes_item.palette, query),
            "色板应保留{name}色系（查询 {query}）：{:?}",
            stripes_item.palette
        );
    }
    assert_eq!(
        backend.item(&stripes_id).unwrap().palette,
        stripes_item.palette
    );
    assert!(
        stripes_item
            .palette
            .iter()
            .all(|color| color.len() == 7 && color.starts_with('#'))
    );

    // 中文标题 / 备注 / 标签搜索。
    let patch = Patch {
        title: Some("海边日落".to_string()),
        note: Some("夏日旅行".to_string()),
        tags: Some(vec![
            "风景".to_string(),
            "旅行".to_string(),
            "旅行".to_string(),
        ]),
        ..Default::default()
    };
    let item = backend.patch(&red_id, &patch).unwrap();
    assert_eq!(item.title, "海边日落");
    assert_eq!(item.tags, vec!["旅行".to_string(), "风景".to_string()]);
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(dir_of(&library, &red_id).join("item.json")).unwrap())
            .unwrap();
    assert_eq!(json["title"], "海边日落");
    assert_eq!(json["note"], "夏日旅行");

    for text in ["海边", "日落", "海边日", "风景", "夏日"] {
        let mut f = filter();
        f.text = text.to_string();
        let page = backend.query(&f, Sort::AddedDesc, 0, 10).unwrap();
        assert_eq!(page.total, 1, "搜索 {text} 应命中 1 条");
        assert_eq!(page.items[0].id, red_id);
    }

    let mut f = filter();
    f.tags = vec!["风景".to_string(), "旅行".to_string()];
    assert_eq!(backend.query(&f, Sort::AddedDesc, 0, 10).unwrap().total, 1);

    let mut f = filter();
    f.exts = vec!["png".to_string()];
    assert_eq!(backend.query(&f, Sort::AddedDesc, 0, 10).unwrap().total, 3);

    let mut f = filter();
    f.favorite = true;
    assert_eq!(backend.query(&f, Sort::AddedDesc, 0, 10).unwrap().total, 0);
    backend
        .patch(
            &red_id,
            &Patch {
                favorite: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(backend.query(&f, Sort::AddedDesc, 0, 10).unwrap().total, 1);
    assert_eq!(backend.counts().unwrap().favorite, 1);

    // 接近红色的筛选应命中红色条目，但不命中蓝色。
    let mut f = filter();
    f.colors = vec!["#FF0000".to_string()];
    let hit: Vec<String> = backend
        .query(&f, Sort::AddedDesc, 0, 10)
        .unwrap()
        .items
        .into_iter()
        .map(|item| item.id)
        .collect();
    assert!(hit.contains(&red_id));
    assert!(!hit.contains(&blue_id));

    // 标签增删。
    let item = backend
        .patch(
            &red_id,
            &Patch {
                add_tags: vec!["精选".to_string()],
                remove_tags: vec!["旅行".to_string()],
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(item.tags, vec!["精选".to_string(), "风景".to_string()]);

    // 文件夹树。
    let parent = backend.create_folder("旅行", None).unwrap();
    let child = backend.create_folder("日本", Some(&parent.id)).unwrap();
    assert_eq!(child.parent.as_deref(), Some(parent.id.as_str()));
    backend
        .patch(
            &red_id,
            &Patch {
                folders: Some(vec![child.id.clone()]),
                ..Default::default()
            },
        )
        .unwrap();
    let mut f = filter();
    f.folders = vec![parent.id.clone()];
    assert_eq!(
        backend.query(&f, Sort::AddedDesc, 0, 10).unwrap().total,
        1,
        "父文件夹筛选应含子文件夹"
    );
    let folders = backend.folders().unwrap();
    assert_eq!(
        folders
            .iter()
            .find(|f| f.id == child.id)
            .unwrap()
            .item_count,
        1
    );
    assert_eq!(
        folders
            .iter()
            .find(|f| f.id == parent.id)
            .unwrap()
            .item_count,
        1,
        "父文件夹计数应聚合子文件夹去重条目数，与点击后展示数量一致"
    );

    let renamed = backend.rename_folder(&child.id, "东京").unwrap();
    assert_eq!(renamed.name, "东京");

    // 移动文件夹后归属跟着 ID 走。
    backend.move_folder(&child.id, None).unwrap();
    assert_eq!(
        backend.query(&f, Sort::AddedDesc, 0, 10).unwrap().total,
        0,
        "子文件夹移走后父筛选不再命中"
    );
    let mut f_child = filter();
    f_child.folders = vec![child.id.clone()];
    assert_eq!(
        backend
            .query(&f_child, Sort::AddedDesc, 0, 10)
            .unwrap()
            .total,
        1
    );
    backend.move_folder(&child.id, Some(&parent.id)).unwrap();
    assert_eq!(backend.query(&f, Sort::AddedDesc, 0, 10).unwrap().total, 1);

    // 批量编辑。
    let all = all_ids(&backend);
    backend
        .patch_many(
            &all,
            &Patch {
                favorite: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(backend.counts().unwrap().favorite, 3);

    // 不能把文件夹移到自己的子文件夹下。
    let a = backend.create_folder("A", None).unwrap();
    let b = backend.create_folder("B", Some(&a.id)).unwrap();
    assert!(matches!(
        backend.move_folder(&a.id, Some(&b.id)),
        Err(CoreError::Unsupported(_))
    ));
    let moved = backend.move_folder(&b.id, None).unwrap();
    assert!(moved.parent.is_none());

    backend.delete_folder(&parent.id).unwrap();
    let folders = backend.folders().unwrap();
    assert!(
        folders
            .iter()
            .all(|f| f.id != parent.id && f.id != child.id)
    );
    assert_eq!(
        backend.item(&red_id).unwrap().folders.len(),
        0,
        "删文件夹不删图"
    );

    // 缩略图：只缩不放，缓存键含 sha/mtime/尺寸。
    let thumb = backend.thumbnail(&red_id, 512).unwrap();
    assert!(thumb.starts_with(library.join(".fullfold/cache/thumbs")));
    assert_eq!(thumb.extension().unwrap(), "jpg");
    let (w, h) = image::image_dimensions(&thumb).unwrap();
    assert_eq!((w, h), (40, 30));
    assert_eq!(backend.thumbnail(&red_id, 512).unwrap(), thumb);
    let thumb_256 = backend.thumbnail(&red_id, 300).unwrap();
    assert!(thumb_256.to_string_lossy().contains("-256.jpg"));
    let thumb_1024 = backend.thumbnail(&red_id, 900).unwrap();
    assert!(thumb_1024.to_string_lossy().contains("-1024.jpg"));
    assert!(fs::read(&thumb).unwrap().starts_with(&[0xFF, 0xD8]));

    // EXIF：PNG 没有 EXIF，返回空字段而不是报错。
    let exif = backend.exif(&red_id).unwrap();
    assert!(exif.camera.is_none() && exif.taken_at.is_none() && exif.iso.is_none());

    // 回收站。
    backend.trash(&[blue_id.clone()]).unwrap();
    let counts = backend.counts().unwrap();
    assert_eq!(counts.trashed, 1);
    assert_eq!(counts.all, 2);
    assert_eq!(backend.item(&blue_id).unwrap().deleted_at.is_some(), true);
    let mut f = filter();
    f.trashed = true;
    assert_eq!(backend.query(&f, Sort::AddedDesc, 0, 10).unwrap().total, 1);

    backend.restore(&[blue_id.clone()]).unwrap();
    assert_eq!(backend.counts().unwrap().trashed, 0);
    assert!(backend.item(&blue_id).unwrap().deleted_at.is_none());

    backend.trash(&[blue_id.clone()]).unwrap();
    assert_eq!(backend.empty_trash().unwrap(), vec![blue_id.clone()]);
    assert!(matches!(
        backend.item(&blue_id),
        Err(CoreError::NotFound(_))
    ));
    assert_eq!(backend.counts().unwrap().all, 2);
    assert!(!library.join(".fullfold/trash").join(&blue_id).exists());

    // 已清空的图可重新导入。
    let report = backend
        .import(vec![ImportSource::Paths(vec![blue])], &mut |_| {})
        .unwrap();
    assert_eq!(report.imported, 1);

    // 关掉重开：内容仍在。
    drop(backend);
    let backend = Fullfold::open(&library).unwrap();
    assert_eq!(backend.counts().unwrap().all, 3);
    assert_eq!(backend.item(&red_id).unwrap().title, "海边日落");
    assert_eq!(
        backend
            .tags()
            .unwrap()
            .iter()
            .map(|t| t.name.clone())
            .collect::<BTreeSet<_>>(),
        BTreeSet::from(["精选".to_string(), "风景".to_string()])
    );

    // 索引删除后可重建。
    drop(backend);
    let index = library.join(".fullfold/index.db");
    let _ = fs::remove_file(&index);
    let _ = fs::remove_file(index.with_extension("db-wal"));
    let _ = fs::remove_file(index.with_extension("db-shm"));
    let backend = Fullfold::open(&library).unwrap();
    assert_eq!(backend.counts().unwrap().all, 3);
    assert_eq!(backend.item(&red_id).unwrap().title, "海边日落");

    // 缩略图缓存删掉后能重建。
    fs::remove_dir_all(library.join(".fullfold/cache/thumbs")).unwrap();
    let thumb = backend.thumbnail(&red_id, 512).unwrap();
    assert!(thumb.is_file());
}

#[test]
fn rescan_finds_external_item_and_ignores_broken_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let source = write_file(
        &tmp.path().join("src"),
        "one.png",
        &png(8, 8, |_, _| [10, 20, 30, 255]),
    );
    let backend = Fullfold::open(&library).unwrap();
    backend
        .import(vec![ImportSource::Paths(vec![source])], &mut |_| {})
        .unwrap();
    assert_eq!(backend.counts().unwrap().all, 1);

    // 外部新增一个合法条目目录。
    let external = library
        .join("2024")
        .join("2024-05")
        .join("cap_01j9x2k4m8q0r3s5t7v9w1y3z9");
    fs::create_dir_all(external.join("files")).unwrap();
    fs::copy(
        item_dirs(&library)[0].join("files/original.png"),
        external.join("files/original.png"),
    )
    .unwrap();
    let json = serde_json::json!({
        "schema_version": 1,
        "id": "cap_01j9x2k4m8q0r3s5t7v9w1y3z9",
        "title": "外部加入",
        "tags": ["外部"],
        "added_at": "2024-05-01T00:00:00.000Z",
        "original_filename": "external.png",
        "ext": "png",
        "bytes": 80,
        "width": 8,
        "height": 8,
        "sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "palette": ["#112233"]
    });
    fs::write(
        external.join("item.json"),
        serde_json::to_vec_pretty(&json).unwrap(),
    )
    .unwrap();

    // 半截目录：没有 item.json，扫描应跳过。
    fs::create_dir_all(library.join("2024/2024-05/cap_broken")).unwrap();
    // 坏 item.json：扫描计入 failed，不阻断重建。
    let corrupt = library.join("2024/2024-05/cap_corrupt");
    fs::create_dir_all(&corrupt).unwrap();
    fs::write(corrupt.join("item.json"), b"{not json").unwrap();

    assert_eq!(backend.counts().unwrap().all, 1, "未 rescan 前索引不变");
    let mut calls = 0;
    let mut last_failed = 0;
    backend
        .rescan(&mut |p| {
            calls += 1;
            last_failed = p.failed;
        })
        .unwrap();
    assert_eq!(calls, 2);
    assert_eq!(last_failed, 1);
    assert_eq!(backend.counts().unwrap().all, 2);
    let mut f = filter();
    f.text = "外部".to_string();
    assert_eq!(backend.query(&f, Sort::AddedDesc, 0, 10).unwrap().total, 1);
}

#[test]
fn palette_is_stable_across_libraries() {
    let bytes = png(48, 48, |x, y| {
        let r = (x * 5) as u8;
        let g = (y * 5) as u8;
        [r, g, 128, 255]
    });
    let tmp = tempfile::tempdir().unwrap();
    let src = write_file(&tmp.path().join("src"), "gradient.png", &bytes);
    let a = Fullfold::open(tmp.path().join("a")).unwrap();
    let b = Fullfold::open(tmp.path().join("b")).unwrap();
    a.import(vec![ImportSource::Paths(vec![src.clone()])], &mut |_| {})
        .unwrap();
    b.import(vec![ImportSource::Paths(vec![src])], &mut |_| {})
        .unwrap();
    let pa = a
        .query(&filter(), Sort::AddedDesc, 0, 1)
        .unwrap()
        .items
        .remove(0)
        .palette;
    let pb = b
        .query(&filter(), Sort::AddedDesc, 0, 1)
        .unwrap()
        .items
        .remove(0)
        .palette;
    assert_eq!(pa, pb);
    assert!(!pa.is_empty() && pa.len() <= 8);
}

#[test]
fn folder_id_shape_and_default_name() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("我的图库");
    let backend = Fullfold::open(&library).unwrap();
    assert_eq!(backend.info().name, "我的图库");
    let folder = backend.create_folder("  摄影  ", None).unwrap();
    assert_eq!(folder.name, "摄影");
    assert!(folder.id.starts_with("fld_"));
    assert_eq!(folder.id.len(), 30);
    assert!(matches!(
        backend.create_folder("   ", None),
        Err(CoreError::Unsupported(_))
    ));
}

#[test]
fn bytes_import_and_unsupported() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let bytes = png(5, 6, |_, _| [1, 2, 3, 255]);
    let report = backend
        .import(
            vec![ImportSource::Bytes {
                bytes,
                filename: "剪贴板.png".to_string(),
            }],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(report.imported, 1);
    let page = backend.query(&filter(), Sort::AddedDesc, 0, 10).unwrap();
    assert_eq!(page.items[0].title, "剪贴板");
    assert_eq!((page.items[0].width, page.items[0].height), (5, 6));

    let report = backend
        .import(
            vec![ImportSource::Bytes {
                bytes: b"not an image".to_vec(),
                filename: "x.heic".to_string(),
            }],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(report.imported, 0);
    assert_eq!(report.failed.len(), 1);
    assert!(report.failed[0].1.contains("不支持") || report.failed[0].1.contains("格式"));

    let report = backend
        .import(
            vec![ImportSource::Paths(vec![tmp.path().join("missing.png")])],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(report.failed.len(), 1);
}

#[test]
fn exif_fields_are_formatted() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/exif.jpg");
    backend
        .import(vec![ImportSource::Paths(vec![fixture])], &mut |_| {})
        .unwrap();
    let id = all_ids(&backend)[0].clone();
    let exif = backend.exif(&id).unwrap();
    assert_eq!(exif.camera.as_deref(), Some("Canon EOS R6"));
    assert_eq!(exif.lens.as_deref(), Some("RF35mm F1.8 MACRO IS STM"));
    assert_eq!(exif.taken_at.as_deref(), Some("2026-10-07 15:55"));
    assert_eq!(exif.iso, Some(400));
    assert_eq!(exif.aperture.as_deref(), Some("f/2.8"));
    assert_eq!(exif.shutter.as_deref(), Some("1/250 s"));
    assert_eq!(exif.focal.as_deref(), Some("35 mm"));
}

#[test]
fn exif_orientation_is_applied_to_dimensions_and_thumbnail() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/oriented.jpg");
    backend
        .import(vec![ImportSource::Paths(vec![fixture])], &mut |_| {})
        .unwrap();
    let id = all_ids(&backend)[0].clone();
    let summary = backend
        .query(&filter(), Sort::AddedDesc, 0, 1)
        .unwrap()
        .items
        .remove(0);
    assert_eq!((summary.width, summary.height), (30, 40));
    let thumb = backend.thumbnail(&id, 512).unwrap();
    assert_eq!(image::image_dimensions(thumb).unwrap(), (30, 40));
}

#[test]
fn thumbnail_concurrent_calls_share_one_file() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let source = write_file(
        &tmp.path().join("src"),
        "big.png",
        &png(320, 200, |x, y| [x as u8, y as u8, 77, 255]),
    );
    backend
        .import(vec![ImportSource::Paths(vec![source])], &mut |_| {})
        .unwrap();
    let id = all_ids(&backend)[0].clone();
    let paths = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8)
            .map(|_| scope.spawn(|| backend.thumbnail(&id, 512)))
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap().unwrap())
            .collect::<Vec<_>>()
    });
    assert!(paths.iter().all(|path| path == &paths[0]));
    let (w, h) = image::image_dimensions(&paths[0]).unwrap();
    assert_eq!((w, h), (320, 200));
    assert!(fs::read(&paths[0]).unwrap().starts_with(&[0xFF, 0xD8]));
}

#[test]
fn folder_delete_subtree_keeps_items() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let source = write_file(
        &tmp.path().join("src"),
        "x.png",
        &png(3, 3, |_, _| [9, 9, 9, 255]),
    );
    backend
        .import(vec![ImportSource::Paths(vec![source])], &mut |_| {})
        .unwrap();
    let id = all_ids(&backend)[0].clone();
    let parent: FolderId = backend.create_folder("父", None).unwrap().id;
    let child: FolderId = backend.create_folder("子", Some(&parent)).unwrap().id;
    backend
        .patch(
            &id,
            &Patch {
                folders: Some(vec![child.clone()]),
                ..Default::default()
            },
        )
        .unwrap();
    backend.delete_folder(&parent).unwrap();
    assert!(backend.folders().unwrap().is_empty());
    let item = backend.item(&id).unwrap();
    assert!(item.folders.is_empty());
    assert_eq!(backend.counts().unwrap().all, 1);
}

#[test]
fn search_special_characters_do_not_error() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let source = write_file(
        &tmp.path().join("src"),
        "special.png",
        &png(4, 4, |_, _| [7, 8, 9, 255]),
    );
    backend
        .import(vec![ImportSource::Paths(vec![source])], &mut |_| {})
        .unwrap();
    let id = all_ids(&backend)[0].clone();
    backend
        .patch(
            &id,
            &Patch {
                title: Some("100% 折扣 *特别*".to_string()),
                note: Some("他说\"好看\"".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    for text in ["100%", "100% 折", "*特别*", "特别", "\"好看\""] {
        let mut f = filter();
        f.text = text.to_string();
        let page = backend.query(&f, Sort::AddedDesc, 0, 10).unwrap();
        assert_eq!(page.total, 1, "搜索 {text:?} 应命中且不报错");
    }
}

#[test]
fn fully_transparent_image_has_no_palette_and_thumbnail_works() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let source = write_file(
        &tmp.path().join("src"),
        "clear.png",
        &png(12, 12, |_, _| [0, 0, 0, 0]),
    );
    backend
        .import(vec![ImportSource::Paths(vec![source])], &mut |_| {})
        .unwrap();
    let id = all_ids(&backend)[0].clone();
    assert!(backend.item(&id).unwrap().palette.is_empty());
    let thumb = backend.thumbnail(&id, 512).unwrap();
    assert_eq!(image::image_dimensions(thumb).unwrap(), (12, 12));
}

#[test]
fn add_remove_folders_original_path_purge_and_source_url() {
    let tmp = tempfile::tempdir().unwrap();
    let backend = Fullfold::open(tmp.path().join("lib")).unwrap();
    let src = write_file(
        &tmp.path().join("src"),
        "demo.png",
        &png(16, 16, |_, _| [20, 120, 240, 255]),
    );
    let report = backend
        .import(vec![ImportSource::Paths(vec![src])], &mut |_| {})
        .unwrap();
    assert_eq!(report.imported, 1);
    assert_eq!(report.imported_ids.len(), 1);
    let id = report.imported_ids[0].clone();

    let orig = backend.original_path(&id).unwrap();
    assert!(orig.is_file());

    let f1 = backend.create_folder("灵感", None).unwrap();
    let f2 = backend.create_folder("界面", None).unwrap();
    backend
        .patch(
            &id,
            &Patch {
                add_folders: vec![f1.id.clone()],
                source_url: Some("https://resurf.so".into()),
                ..Default::default()
            },
        )
        .unwrap();
    backend
        .patch(
            &id,
            &Patch {
                add_folders: vec![f2.id.clone()],
                ..Default::default()
            },
        )
        .unwrap();
    let item = backend.item(&id).unwrap();
    assert_eq!(item.folders, vec![f1.id.clone(), f2.id.clone()]);
    assert_eq!(item.source_url.as_deref(), Some("https://resurf.so"));

    backend
        .patch(
            &id,
            &Patch {
                remove_folders: vec![f1.id.clone()],
                source_url: Some("".into()),
                ..Default::default()
            },
        )
        .unwrap();
    let item = backend.item(&id).unwrap();
    assert_eq!(item.folders, vec![f2.id.clone()]);
    assert_eq!(item.source_url, None);

    // 未进回收站时 purge 不删
    assert_eq!(backend.purge(&[id.clone()]).unwrap(), 0);
    backend.trash(&[id.clone()]).unwrap();
    assert_eq!(backend.purge(&[id.clone()]).unwrap(), 1);
    assert!(backend.item(&id).is_err());
}

#[test]
fn confirmed_trash_rechecks_snapshot_and_never_deletes_new_or_restored_items() {
    let tmp = tempfile::tempdir().unwrap();
    let b = Fullfold::open(tmp.path().join("lib")).unwrap();
    let paths = (1..=3).map(|n| write_file(&tmp.path().join("src"), &format!("{n}.png"),
        &png(8, 8, |_, _| [n, 0, 0, 255]))).collect();
    let ids = b.import(vec![ImportSource::Paths(paths)], &mut |_| {}).unwrap().imported_ids;
    assert_eq!(ids.len(), 3);
    assert!(b.trash_snapshot().unwrap().is_empty());
    b.trash(&ids[..2]).unwrap();
    let first = b.trash_snapshot().unwrap();
    b.trash(&ids[2..]).unwrap();
    assert!(b.purge_confirmed(&first).unwrap().is_none());
    b.restore(&ids[..1]).unwrap();
    assert!(b.restore_outcome(&ids[..1]).unwrap().succeeded.is_empty());
    assert!(b.purge_confirmed(&first).unwrap().is_none());
    let next = b.trash_snapshot().unwrap();
    assert_eq!(next.len(), 2);
    assert!(!next.contains_key(&ids[0]));
    let done = b.purge_confirmed(&next).unwrap().unwrap();
    assert_eq!(done.deleted, next.into_keys().collect::<Vec<_>>());
    assert!(b.original_path(&ids[0]).unwrap().is_file());
}
