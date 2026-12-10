//! 旧图库兼容回归：历史版本写入的视频条目（`kind = "video"`、`schema_version = 2`）
//! 必须能被安全读取，绝不能让打开图库或任何查询报错；它们不出现在列表、计数、
//! 标签与文件夹统计中，但磁盘文件与 `item()` 读取保持可用。

use std::fs;
use std::path::{Path, PathBuf};

use fullfold_core::{Backend, Filter, Fullfold, ItemKind, ScopeFilter, Sort};
use image::ImageEncoder;

fn library_year_month(library: &Path, id: &str) -> PathBuf {
    let dir = library.join("2026").join("2026-12").join(id);
    fs::create_dir_all(dir.join("files")).unwrap();
    dir
}

fn write_legacy_video_item(library: &Path, id: &str) -> PathBuf {
    let dir = library_year_month(library, id);
    let item = serde_json::json!({
        "schema_version": 2,
        "id": id,
        "title": "历史视频",
        "kind": "video",
        "status": "filed",
        "added_at": "2026-12-01T00:00:00Z",
        "original_filename": "clip.mp4",
        "ext": "mp4",
        "bytes": 4,
        "width": 64,
        "height": 36,
        "sha256": "a".repeat(64),
        "duration_ms": 4200,
        "source_url": "https://example.com/videos/legacy",
        "cover": "files/poster.jpg"
    });
    fs::write(dir.join("item.json"), serde_json::to_vec_pretty(&item).unwrap()).unwrap();
    fs::write(dir.join("files").join("original.mp4"), [1u8, 2, 3, 4]).unwrap();
    fs::write(dir.join("files").join("poster.jpg"), [0xffu8, 0xd8, 0xff, 0xd9]).unwrap();
    dir
}

fn write_png(path: &Path) {
    let mut bytes = Vec::new();
    let pixels = [255u8, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255];
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(&pixels, 2, 2, image::ExtendedColorType::Rgba8)
        .unwrap();
    fs::write(path, bytes).unwrap();
}

fn assert_video_hidden(backend: &Fullfold, video_id: &str) {
    let counts = backend.counts().unwrap();
    assert_eq!(counts.all, 1, "只有真实图片计入全部");
    let page = backend.query(&Filter::default(), Sort::AddedDesc, 0, 100).unwrap();
    assert_eq!(page.total, 1);
    assert!(
        page.items.iter().all(|item| item.kind == ItemKind::Image),
        "视频条目不得出现在任何列表结果"
    );
    assert_eq!(
        backend
            .query(&Filter::default(), Sort::TitleAsc, 0, 100)
            .unwrap()
            .items
            .len(),
        1
    );
    // 图库只有那张真实图片；剪藏（文章）里没有任何条目。
    let gallery = Filter {
        scope: Some(ScopeFilter::Gallery),
        ..Default::default()
    };
    assert_eq!(
        backend.query(&gallery, Sort::AddedDesc, 0, 100).unwrap().total,
        1
    );
    let clips = Filter {
        scope: Some(ScopeFilter::Clips),
        ..Default::default()
    };
    assert_eq!(
        backend.query(&clips, Sort::AddedDesc, 0, 100).unwrap().total,
        0
    );
    for scope in [ScopeFilter::Gallery, ScopeFilter::Clips] {
        assert!(backend.tags_for(Some(scope)).unwrap().is_empty());
        assert!(backend.folders_for(Some(scope)).unwrap().is_empty());
    }
    let item = backend.item(&video_id.to_string()).unwrap();
    assert_eq!(item.kind, ItemKind::Video, "历史视频条目仍可解析");
    assert_eq!(item.duration_ms, 4200);
}

#[test]
fn legacy_video_items_stay_readable_but_never_listed() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let video_id = "cap_01JVIDEO00000000000000000";
    let video_dir = write_legacy_video_item(&library, video_id);
    let source = tmp.path().join("cover.png");
    write_png(&source);

    // 第一次打开：索引从零构建，视频条目被索引但仍不参与任何查询。
    let backend = Fullfold::open(&library).unwrap();
    backend
        .import(vec![fullfold_core::ImportSource::Paths(vec![source.clone()])], &mut |_| {})
        .unwrap();
    assert_video_hidden(&backend, video_id);
    drop(backend);

    // 删掉索引强制重建：索引不是真相源，重建后结果必须与第一次完全一致。
    let index = library.join(".fullfold").join("index.db");
    assert!(index.is_file());
    fs::remove_file(&index).unwrap();
    let backend = Fullfold::open(&library).unwrap();
    assert_video_hidden(&backend, video_id);
    drop(backend);

    assert!(video_dir.join("files").join("original.mp4").is_file());
    assert!(video_dir.join("files").join("poster.jpg").is_file());
}
