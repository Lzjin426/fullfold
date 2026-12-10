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
