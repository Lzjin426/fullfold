//! 「全部」视图整理状态筛选：未分类 / 未标签及其与标签、文件夹、搜索的组合。

use std::fs;
use std::path::{Path, PathBuf};

use fullfold_core::{Backend, Filter, Fullfold, ImportSource, ItemId, Patch, Sort};
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use tempfile::TempDir;

fn png(color: [u8; 4]) -> Vec<u8> {
    let pixels: Vec<u8> = color.iter().copied().cycle().take(4 * 4 * 4).collect();
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&pixels, 4, 4, ExtendedColorType::Rgba8)
        .expect("编码 PNG");
    bytes
}

fn write_source(dir: &Path, name: &str, color: [u8; 4]) -> PathBuf {
    fs::create_dir_all(dir).unwrap();
    let path = dir.join(name);
    fs::write(&path, png(color)).unwrap();
    path
}

fn id_by_title(backend: &Fullfold, title: &str) -> ItemId {
    backend
        .query(&Filter::default(), Sort::TitleAsc, 0, 100)
        .unwrap()
        .items
        .into_iter()
        .find(|item| item.title == title)
        .unwrap_or_else(|| panic!("找不到标题 {title}"))
        .id
}

fn titles(backend: &Fullfold, filter: Filter) -> Vec<String> {
    backend
        .query(&filter, Sort::TitleAsc, 0, 100)
        .unwrap()
        .items
        .into_iter()
        .map(|item| item.title)
        .collect()
}

/// alpha：有文件夹 + 有标签；beta：无文件夹 + 有标签；
/// gamma：有文件夹 + 无标签；delta：无文件夹 + 无标签（收藏）。
fn setup() -> (TempDir, Fullfold) {
    let tmp = TempDir::new().unwrap();
    let library = tmp.path().join("library");
    let sources = tmp.path().join("sources");
    let backend = Fullfold::open(&library).unwrap();

    let paths = vec![
        write_source(&sources, "alpha.png", [220, 30, 30, 255]),
        write_source(&sources, "beta.png", [30, 200, 60, 255]),
        write_source(&sources, "gamma.png", [40, 70, 220, 255]),
        write_source(&sources, "delta.png", [250, 250, 250, 255]),
    ];
    let report = backend
        .import(vec![ImportSource::Paths(paths)], &mut |_| {})
        .unwrap();
    assert_eq!(report.imported, 4);

    let work = backend.create_folder("Work", None).unwrap();
    let personal = backend.create_folder("Personal", None).unwrap();
    let alpha = id_by_title(&backend, "alpha");
    let beta = id_by_title(&backend, "beta");
    let gamma = id_by_title(&backend, "gamma");
    let delta = id_by_title(&backend, "delta");

    backend
        .patch(
            &alpha,
            &Patch {
                folders: Some(vec![work.id.clone()]),
                tags: Some(vec!["red".into()]),
                ..Default::default()
            },
        )
        .unwrap();
    backend
        .patch(
            &beta,
            &Patch {
                tags: Some(vec!["blue".into()]),
                ..Default::default()
            },
        )
        .unwrap();
    backend
        .patch(
            &gamma,
            &Patch {
                folders: Some(vec![personal.id.clone()]),
                ..Default::default()
            },
        )
        .unwrap();
    backend
        .patch(
            &delta,
            &Patch {
                favorite: Some(true),
                ..Default::default()
            },
        )
        .unwrap();

    // 让 personal 的 id 在测试里可用，同时验证文件夹确实创建成功。
    assert_eq!(backend.folders().unwrap().len(), 2);
    (tmp, backend)
}

#[test]
fn uncategorized_returns_items_without_any_folder() {
    let (_tmp, backend) = setup();
    let page = titles(
        &backend,
        Filter {
            uncategorized: true,
            ..Default::default()
        },
    );
    assert_eq!(page, vec!["beta".to_string(), "delta".to_string()]);
}

#[test]
fn untagged_returns_items_without_any_tag() {
    let (_tmp, backend) = setup();
    let page = titles(
        &backend,
        Filter {
            untagged: true,
            ..Default::default()
        },
    );
    assert_eq!(page, vec!["delta".to_string(), "gamma".to_string()]);
}

#[test]
fn uncategorized_and_untagged_intersect() {
    let (_tmp, backend) = setup();
    let page = titles(
        &backend,
        Filter {
            uncategorized: true,
            untagged: true,
            ..Default::default()
        },
    );
    assert_eq!(page, vec!["delta".to_string()]);
}

#[test]
fn status_filters_combine_with_tag_folder_search_and_favorite() {
    let (_tmp, backend) = setup();

    // 未分类 + 标签 blue → beta。
    let page = titles(
        &backend,
        Filter {
            uncategorized: true,
            tags: vec!["blue".into()],
            ..Default::default()
        },
    );
    assert_eq!(page, vec!["beta".to_string()]);

    // 未标签 + 文件夹 Personal → gamma（含子文件夹的现有语义不变）。
    let personal = backend
        .folders()
        .unwrap()
        .into_iter()
        .find(|f| f.name == "Personal")
        .unwrap();
    let page = titles(
        &backend,
        Filter {
            untagged: true,
            folders: vec![personal.id],
            ..Default::default()
        },
    );
    assert_eq!(page, vec!["gamma".to_string()]);

    // 未分类 + 未标签 + 收藏 + 搜索词 → 仍只剩 delta。
    let page = titles(
        &backend,
        Filter {
            uncategorized: true,
            untagged: true,
            favorite: true,
            text: "delta".into(),
            ..Default::default()
        },
    );
    assert_eq!(page, vec!["delta".to_string()]);
}

#[test]
fn archived_and_trashed_items_stay_out_of_status_filters() {
    let (_tmp, backend) = setup();
    let delta = id_by_title(&backend, "delta");
    backend
        .patch(
            &delta,
            &Patch {
                status: Some(fullfold_core::ItemStatus::Archived),
                ..Default::default()
            },
        )
        .unwrap();
    let page = titles(
        &backend,
        Filter {
            uncategorized: true,
            untagged: true,
            ..Default::default()
        },
    );
    assert!(page.is_empty(), "归档项不应出现在「全部」整理状态筛选里");
}

#[test]
fn source_paths_with_prefix_tracks_trash_and_restore() {
    let (_tmp, backend) = setup();
    let delta = id_by_title(&backend, "delta");
    let prefix = fullfold_core::quiet_gallery::APPLE_PHOTO_SOURCE_PREFIX;
    let src = format!("{prefix}ASSET-123/L0/001");
    backend
        .patch_many(
            &[delta.clone()],
            &Patch {
                source_path: Some(src.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(backend.source_paths_with_prefix(prefix).unwrap(), vec![src.clone()]);
    assert_eq!(
        fullfold_core::apple_photos::apple_local_id_from_source_path(&src),
        Some("ASSET-123/L0/001")
    );
    backend.trash(&[delta.clone()]).unwrap();
    assert!(backend.source_paths_with_prefix(prefix).unwrap().is_empty());
    backend.restore(&[delta]).unwrap();
    assert_eq!(backend.source_paths_with_prefix(prefix).unwrap(), vec![src]);
}

fn png_sized(w: u32, h: u32, color: [u8; 4]) -> Vec<u8> {
    let pixels: Vec<u8> = color.iter().copied().cycle().take((w * h * 4) as usize).collect();
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&pixels, w, h, ExtendedColorType::Rgba8)
        .expect("编码 PNG");
    bytes
}

#[test]
fn import_with_source_path_atomic_dedupe_backfill_and_conflict() {
    let tmp = TempDir::new().unwrap();
    let lib_a = Fullfold::open(&tmp.path().join("lib-a")).unwrap();
    let lib_b = Fullfold::open(&tmp.path().join("lib-b")).unwrap();
    let prefix = fullfold_core::quiet_gallery::APPLE_PHOTO_SOURCE_PREFIX;

    // 1. 原子落盘：首次带显式来源导入直接写入 item.json 与 SQLite 索引（含通配符字面量 % / _）。
    let bytes_a = png([10, 20, 30, 255]);
    let src_a = format!("{prefix}A_1%2/L0/001");
    let rep = lib_a
        .import(
            vec![ImportSource::Bytes { bytes: bytes_a.clone(), filename: "a.png".into() }.with_source_path(src_a.clone())],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(rep.imported, 1);
    assert!(rep.failed.is_empty());
    assert_eq!(lib_a.item(&rep.imported_ids[0]).unwrap().source_path.as_deref(), Some(src_a.as_str()));
    assert_eq!(lib_a.source_paths_with_prefix(prefix).unwrap(), vec![src_a.clone()]);
    assert!(lib_b.source_paths_with_prefix(prefix).unwrap().is_empty(), "切库后不应泄漏旧库已导入 ID");

    // 2. 同来源重复导入：静默计入 duplicates，不报错、不重复创建。
    let rep_same = lib_a
        .import(
            vec![ImportSource::Bytes { bytes: bytes_a.clone(), filename: "a-copy.png".into() }.with_source_path(src_a.clone())],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(rep_same.duplicates, 1);
    assert!(rep_same.failed.is_empty());

    // 3. 历史空来源 SHA 重复重导：安全补齐空 source_path。
    let bytes_b = png([40, 50, 60, 255]);
    let rep_old = lib_a
        .import(vec![ImportSource::Bytes { bytes: bytes_b.clone(), filename: "old.png".into() }], &mut |_| {})
        .unwrap();
    assert_eq!(lib_a.item(&rep_old.imported_ids[0]).unwrap().source_path, None);
    let src_b = format!("{prefix}B/L0/002");
    let rep_backfill = lib_a
        .import(
            vec![ImportSource::Bytes { bytes: bytes_b, filename: "new-name.png".into() }.with_source_path(src_b.clone())],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(rep_backfill.duplicates, 1);
    assert!(rep_backfill.failed.is_empty());
    assert_eq!(lib_a.item(&rep_old.imported_ids[0]).unwrap().source_path.as_deref(), Some(src_b.as_str()));

    // 4. 非空异来源 SHA 冲突：绝不覆盖原来源，且明确报错在 failed。
    let src_other = format!("{prefix}OTHER/L0/999");
    let rep_conflict = lib_a
        .import(
            vec![ImportSource::Bytes { bytes: bytes_a.clone(), filename: "conflict.png".into() }.with_source_path(src_other)],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(rep_conflict.imported, 0);
    assert_eq!(rep_conflict.failed.len(), 1);
    assert!(rep_conflict.failed[0].1.contains("未覆盖"));
    assert_eq!(lib_a.item(&rep.imported_ids[0]).unwrap().source_path.as_deref(), Some(src_a.as_str()));

    // 5. 回收站内重复条目：不静默恢复或覆盖来源。
    lib_a.trash(&rep.imported_ids).unwrap();
    assert_eq!(lib_a.source_paths_with_prefix(prefix).unwrap(), vec![src_b]);
    let rep_trashed = lib_a
        .import(
            vec![ImportSource::Bytes { bytes: bytes_a, filename: "trashed.png".into() }.with_source_path(format!("{prefix}C/L0/003"))],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(rep_trashed.failed.len(), 1);
    assert!(rep_trashed.failed[0].1.contains("回收站"));
}

#[test]
fn orientation_filter_landscape_portrait_square_combo_and_clear() {
    use fullfold_core::OrientationFilter;
    let tmp = TempDir::new().unwrap();
    let backend = Fullfold::open(&tmp.path().join("lib")).unwrap();
    let rep = backend
        .import(
            vec![
                ImportSource::Bytes { bytes: png_sized(8, 4, [1, 2, 3, 255]), filename: "land.png".into() },
                ImportSource::Bytes { bytes: png_sized(4, 8, [4, 5, 6, 255]), filename: "port.png".into() },
                ImportSource::Bytes { bytes: png_sized(6, 6, [7, 8, 9, 255]), filename: "sq.png".into() },
            ],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(rep.imported, 3);
    backend
        .patch(&id_by_title(&backend, "land"), &Patch { favorite: Some(true), ..Default::default() })
        .unwrap();
    assert_eq!(
        titles(&backend, Filter { orientation: Some(OrientationFilter::Landscape), ..Default::default() }),
        vec!["land".to_string()]
    );
    assert_eq!(
        titles(&backend, Filter { orientation: Some(OrientationFilter::Portrait), ..Default::default() }),
        vec!["port".to_string()]
    );
    assert!(
        titles(&backend, Filter { orientation: Some(OrientationFilter::Portrait), favorite: true, ..Default::default() }).is_empty()
    );
    assert_eq!(
        titles(&backend, Filter { orientation: None, ..Default::default() }),
        vec!["land".to_string(), "port".to_string(), "sq".to_string()]
    );
}

#[test]
fn same_source_retry_repairs_stale_sqlite_index_without_touching_tags() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("lib");
    let backend = Fullfold::open(&root).unwrap();
    let prefix = fullfold_core::quiet_gallery::APPLE_PHOTO_SOURCE_PREFIX;
    let src_a = format!("{prefix}RETRY-A/L0/001");
    let src_other = format!("{prefix}OTHER-B/L0/002");
    let bytes_a = png([11, 22, 33, 255]);
    let bytes_b = png([44, 55, 66, 255]);

    let rep_a = backend
        .import(
            vec![ImportSource::Bytes { bytes: bytes_a.clone(), filename: "a.png".into() }.with_source_path(src_a.clone())],
            &mut |_| {},
        )
        .unwrap();
    let id_a = rep_a.imported_ids[0].clone();
    backend
        .patch(&id_a, &Patch { add_tags: vec!["keep-me".into()], ..Default::default() })
        .unwrap();
    let rep_b = backend
        .import(
            vec![ImportSource::Bytes { bytes: bytes_b, filename: "b.png".into() }.with_source_path(src_other.clone())],
            &mut |_| {},
        )
        .unwrap();
    let id_b = rep_b.imported_ids[0].clone();

    // 模拟 write_item_json 成功后 DB 更新失败：直接清空 SQLite 中 id_a 的 source_path，item.json 仍保留。
    let conn = rusqlite::Connection::open(root.join(".fullfold").join("index.db")).unwrap();
    conn.execute("UPDATE items SET source_path = NULL WHERE id = ?1", [&id_a]).unwrap();
    drop(conn);
    assert_eq!(backend.source_paths_with_prefix(prefix).unwrap(), vec![src_other.clone()]);

    // 同源重试：应修复 SQLite 索引，且不创建重复项、不改动标签与 id_b 来源。
    let retry = backend
        .import(
            vec![ImportSource::Bytes { bytes: bytes_a, filename: "a-retry.png".into() }.with_source_path(src_a.clone())],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(retry.imported, 0);
    assert_eq!(retry.duplicates, 1);
    assert!(retry.failed.is_empty());

    let mut found = backend.source_paths_with_prefix(prefix).unwrap();
    found.sort();
    let mut expected = vec![src_other.clone(), src_a.clone()];
    expected.sort();
    assert_eq!(found, expected, "同源重试后陈旧 SQLite 索引应已修复");
    assert_eq!(backend.item(&id_a).unwrap().tags, vec!["keep-me".to_string()]);
    assert_eq!(backend.item(&id_b).unwrap().source_path.as_deref(), Some(src_other.as_str()));
}

#[test]
fn import_with_source_path_expands_directory_like_plain_paths() {
    let tmp = TempDir::new().unwrap();
    let lib = Fullfold::open(&tmp.path().join("lib")).unwrap();
    let dir = tmp.path().join("sources");
    write_source(&dir.join("nested"), "one.png", [11, 22, 33, 255]);
    write_source(&dir, "two.png", [44, 55, 66, 255]);
    let src = "apple-photo://DIR/L0/001";
    let rep = lib
        .import(
            vec![ImportSource::Paths(vec![dir]).with_source_path(src)],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(rep.imported, 2, "failed={:?}", rep.failed);
    assert!(rep.failed.is_empty());
    let page = lib.query(&Filter::default(), Sort::AddedDesc, 0, 10).unwrap();
    assert_eq!(page.total, 2);
    for item in &page.items {
        assert_eq!(lib.item(&item.id).unwrap().source_path.as_deref(), Some(src));
    }
}
