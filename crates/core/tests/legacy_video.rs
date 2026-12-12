//! 旧图库兼容回归：历史版本写入的视频条目（`kind = "video"`、`schema_version = 2`）
//! 必须能被安全读取；新口径下它属于「网页剪藏」空间，出现在剪藏与「全部」的列表、
//! 计数、标签与文件夹统计中，但绝不能进入图库空间；磁盘文件与可播放原片保持可用。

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

fn assert_video_in_clips(backend: &Fullfold, video_id: &str) {
    let counts = backend.counts().unwrap();
    assert_eq!(counts.all, 2, "图片与视频都计入全部");
    let clips = backend
        .counts_for(Some(ScopeFilter::Clips))
        .unwrap();
    assert_eq!(clips.all, 1, "视频条目属于剪藏空间");
    let gallery = backend
        .counts_for(Some(ScopeFilter::Gallery))
        .unwrap();
    assert_eq!(gallery.all, 1, "视频不得计入图库");

    let page = backend.query(&Filter::default(), Sort::AddedDesc, 0, 100).unwrap();
    assert_eq!(page.total, 2, "「全部」视图同时包含图片与视频");
    assert!(page.items.iter().any(|item| item.kind == ItemKind::Video));

    let gallery_filter = Filter {
        scope: Some(ScopeFilter::Gallery),
        ..Default::default()
    };
    let page = backend
        .query(&gallery_filter, Sort::AddedDesc, 0, 100)
        .unwrap();
    assert_eq!(page.total, 1);
    assert!(page.items.iter().all(|item| item.kind == ItemKind::Image));

    let clips_filter = Filter {
        scope: Some(ScopeFilter::Clips),
        ..Default::default()
    };
    let page = backend.query(&clips_filter, Sort::AddedDesc, 0, 100).unwrap();
    assert_eq!(page.total, 1, "剪藏视图必须包含视频");
    assert_eq!(page.items[0].kind, ItemKind::Video);
    assert_eq!(page.items[0].duration_ms, 4200);
    assert!(!page.items[0].video_ready, "旧条目没有 video_file 字段");

    let item = backend.item(&video_id.to_string()).unwrap();
    assert_eq!(item.kind, ItemKind::Video, "历史视频条目仍可解析");
    assert_eq!(item.duration_ms, 4200);
    // 旧条目的可播放原片仍在原位置：original_path 返回它而不是封面。
    let original = backend.original_path(&video_id.to_string()).unwrap();
    assert_eq!(original.file_name().and_then(|name| name.to_str()), Some("original.mp4"));
}

#[test]
fn legacy_video_items_stay_readable_and_join_the_clips_scope() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("library");
    let video_id = "cap_01JVIDEO00000000000000000";
    let video_dir = write_legacy_video_item(&library, video_id);
    let source = tmp.path().join("cover.png");
    write_png(&source);

    // 第一次打开：索引从零构建，视频条目参与剪藏口径的全部查询。
    let backend = Fullfold::open(&library).unwrap();
    backend
        .import(vec![fullfold_core::ImportSource::Paths(vec![source.clone()])], &mut |_| {})
        .unwrap();
    assert_video_in_clips(&backend, video_id);
    drop(backend);

    // 删掉索引强制重建：索引不是真相源，重建后结果必须与第一次完全一致。
    let index = library.join(".fullfold").join("index.db");
    assert!(index.is_file());
    fs::remove_file(&index).unwrap();
    let backend = Fullfold::open(&library).unwrap();
    assert_video_in_clips(&backend, video_id);
    drop(backend);

    assert!(video_dir.join("files").join("original.mp4").is_file());
    assert!(video_dir.join("files").join("poster.jpg").is_file());
}
