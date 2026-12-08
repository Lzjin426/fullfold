//! 视频导入与图库范围相关的集成测试。
//!
//! 素材 `fixtures/sample.mp4`（64×36、1 秒、H.264）与 `fixtures/rotated.mp4`
//! （同一视频流，容器里带 90° 显示旋转，显示尺寸应为 36×64）。

use std::fs;
use std::path::{Path, PathBuf};

use fullfold_core::{
    Backend, CoreError, Filter, Fullfold, ImportSource, ItemId, ItemKind, ScopeFilter, Sort,
};
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn png_bytes() -> Vec<u8> {
    let pixels: Vec<u8> = [10u8, 120, 200, 255]
        .iter()
        .copied()
        .cycle()
        .take(4 * 4 * 4)
        .collect();
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(&pixels, 4, 4, ExtendedColorType::Rgba8)
        .expect("编码 PNG");
    bytes
}

/// 库根下所有条目目录（`YYYY/YYYY-MM/cap_*`）。
fn item_dirs(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for year in fs::read_dir(root).unwrap().flatten() {
        let is_year_dir = year.file_type().unwrap().is_dir()
            && year
                .file_name()
                .to_string_lossy()
                .chars()
                .all(|c| c.is_ascii_digit());
        if !is_year_dir {
            continue;
        }
        for month in fs::read_dir(year.path()).unwrap().flatten() {
            for item in fs::read_dir(month.path()).unwrap().flatten() {
                if item.path().join("item.json").is_file() {
                    out.push(item.path());
                }
            }
        }
    }
    out.sort();
    out
}

fn read_json(dir: &Path) -> serde_json::Value {
    serde_json::from_slice(&fs::read(dir.join("item.json")).unwrap()).unwrap()
}

fn staging_is_empty(root: &Path) -> bool {
    let staging = fullfold_core::meta_dir(root).join("staging");
    fs::read_dir(staging)
        .map(|mut entries| entries.next().is_none())
        .unwrap_or(true)
}

fn import_paths(backend: &Fullfold, paths: Vec<PathBuf>) -> fullfold_core::ImportReport {
    backend
        .import(vec![ImportSource::Paths(paths)], &mut |_| {})
        .unwrap()
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
fn import_sample(backend: &Fullfold) -> ItemId {
    let report = import_paths(backend, vec![fixture("sample.mp4")]);
    assert_eq!(report.imported, 1, "导入失败：{:?}", report.failed);
    report.imported_ids[0].clone()
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn import_video_writes_item_json_and_files() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    let id = import_sample(&backend);

    let dirs = item_dirs(&library);
    assert_eq!(dirs.len(), 1);
    let dir = &dirs[0];
    let json = read_json(dir);
    assert_eq!(json["kind"], "video");
    assert_eq!(json["schema_version"], 2);
    assert_eq!(json["status"], "inbox");
    assert_eq!(json["ext"], "mp4");
    assert_eq!(json["width"], 64);
    assert_eq!(json["height"], 36);
    assert!(json["duration_ms"].as_u64().unwrap() > 0);
    let source_len = fs::metadata(fixture("sample.mp4")).unwrap().len();
    assert_eq!(json["bytes"].as_u64().unwrap(), source_len);
    assert!(!json["palette"].as_array().unwrap().is_empty());
    assert!(dir.join("files/original.mp4").is_file());
    assert!(dir.join("files/poster.jpg").is_file());
    assert_eq!(
        fs::read(dir.join("files/original.mp4")).unwrap(),
        fs::read(fixture("sample.mp4")).unwrap()
    );

    let item = backend.item(&id).unwrap();
    assert_eq!(item.kind, ItemKind::Video);
    assert!(item.duration_ms > 0);

    let page = backend
        .query(&Filter::default(), Sort::AddedDesc, 0, 10)
        .unwrap();
    assert_eq!(page.items[0].kind, ItemKind::Video);
    assert_eq!(page.items[0].duration_ms, item.duration_ms);

    // 视频没有 EXIF。
    let exif = backend.exif(&id).unwrap();
    assert!(exif.camera.is_none());
    assert!(staging_is_empty(&library));
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn reimport_same_video_is_duplicate() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    import_sample(&backend);

    // 换个文件名同样内容，仍按 sha256 判重。
    let copy = tmp.path().join("改名.mp4");
    fs::copy(fixture("sample.mp4"), &copy).unwrap();
    let report = import_paths(&backend, vec![fixture("sample.mp4"), copy]);
    assert_eq!(report.imported, 0);
    assert_eq!(report.duplicates, 2);
    assert_eq!(item_dirs(&library).len(), 1);
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn thumbnail_uses_poster_and_original_path_is_video() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    let id = import_sample(&backend);

    let thumb = backend.thumbnail(&id, 256).unwrap();
    assert!(thumb.is_file());
    let decoded = image::open(&thumb).unwrap();
    assert_eq!((decoded.width(), decoded.height()), (64, 36));

    let original = backend.original_path(&id).unwrap();
    assert_eq!(original.file_name().unwrap(), "original.mp4");
    assert!(original.is_file());
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn rescan_keeps_kind_and_duration() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    let id = import_sample(&backend);
    let duration = backend.item(&id).unwrap().duration_ms;
    drop(backend);

    // 删索引后重开会全量重建；再显式 rescan 一次。
    fs::remove_file(fullfold_core::meta_dir(&library).join("index.db")).unwrap();
    let backend = Fullfold::open(&library).unwrap();
    backend.rescan(&mut |_| {}).unwrap();
    let page = backend
        .query(&Filter::default(), Sort::AddedDesc, 0, 10)
        .unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items[0].kind, ItemKind::Video);
    assert_eq!(page.items[0].duration_ms, duration);
    assert!(duration > 0);
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn trash_and_restore_video_roundtrip() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    let id = import_sample(&backend);

    backend.trash(std::slice::from_ref(&id)).unwrap();
    assert_eq!(backend.counts().unwrap().trashed, 1);
    assert!(item_dirs(&library).is_empty());
    let mut trashed = Filter::default();
    trashed.trashed = true;
    let page = backend.query(&trashed, Sort::AddedDesc, 0, 10).unwrap();
    assert_eq!(page.items[0].kind, ItemKind::Video);
    assert!(backend.original_path(&id).unwrap().is_file());

    backend.restore(std::slice::from_ref(&id)).unwrap();
    assert_eq!(backend.counts().unwrap().trashed, 0);
    assert_eq!(item_dirs(&library).len(), 1);
    let item = backend.item(&id).unwrap();
    assert_eq!(item.kind, ItemKind::Video);
    assert!(item.deleted_at.is_none());
    assert!(backend.thumbnail(&id, 256).unwrap().is_file());
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn rotated_video_reports_display_dimensions() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    let report = import_paths(&backend, vec![fixture("rotated.mp4")]);
    assert_eq!(report.imported, 1, "导入失败：{:?}", report.failed);
    let item = backend.item(&report.imported_ids[0]).unwrap();
    assert_eq!((item.width, item.height), (36, 64), "竖拍视频应是竖向宽高");

    // 封面帧也已按显示方向旋转。
    let dir = &item_dirs(&library)[0];
    let poster = image::open(dir.join("files/poster.jpg")).unwrap();
    assert_eq!((poster.width(), poster.height()), (36, 64));
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn corrupt_video_fails_and_cleans_staging() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    let bogus = tmp.path().join("坏视频.mp4");
    let noise: Vec<u8> = (0..4096u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    fs::write(&bogus, noise).unwrap();

    let report = import_paths(&backend, vec![bogus]);
    assert_eq!(report.imported, 0);
    assert_eq!(report.failed.len(), 1);
    assert_eq!(report.failed[0].0, "坏视频.mp4");
    assert!(item_dirs(&library).is_empty());
    assert!(staging_is_empty(&library), "失败后 staging 应清理干净");
    assert_eq!(backend.counts().unwrap().all, 0);
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn gallery_scope_includes_video_but_clips_does_not() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    import_sample(&backend);
    backend
        .import(
            vec![ImportSource::Bytes {
                bytes: png_bytes(),
                filename: "图.png".to_string(),
            }],
            &mut |_| {},
        )
        .unwrap();

    let mut gallery = Filter::default();
    gallery.scope = Some(ScopeFilter::Gallery);
    assert_eq!(
        backend
            .query(&gallery, Sort::AddedDesc, 0, 10)
            .unwrap()
            .total,
        2
    );
    assert_eq!(
        backend.counts_for(Some(ScopeFilter::Gallery)).unwrap().all,
        2
    );

    let mut clips = Filter::default();
    clips.scope = Some(ScopeFilter::Clips);
    assert_eq!(
        backend.query(&clips, Sort::AddedDesc, 0, 10).unwrap().total,
        0
    );
    assert_eq!(backend.counts_for(Some(ScopeFilter::Clips)).unwrap().all, 0);

    let mut only_video = Filter::default();
    only_video.kind = Some(ItemKind::Video);
    assert_eq!(
        backend
            .query(&only_video, Sort::AddedDesc, 0, 10)
            .unwrap()
            .total,
        1
    );
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
#[test]
fn folder_import_picks_up_videos() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let source = tmp.path().join("src");
    fs::create_dir_all(&source).unwrap();
    fs::copy(fixture("sample.mp4"), source.join("a.MP4")).unwrap();
    fs::write(source.join("b.png"), png_bytes()).unwrap();
    fs::write(source.join("readme.txt"), b"skip").unwrap();
    let backend = Fullfold::open(&library).unwrap();
    let report = import_paths(&backend, vec![source]);
    assert_eq!(report.imported, 2, "失败：{:?}", report.failed);
}

#[test]
fn image_items_still_write_schema_version_1() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    backend
        .import(
            vec![ImportSource::Bytes {
                bytes: png_bytes(),
                filename: "图.png".to_string(),
            }],
            &mut |_| {},
        )
        .unwrap();
    let dir = &item_dirs(&library)[0];
    let json = read_json(dir);
    assert_eq!(json["schema_version"], 1);
    assert_eq!(json["kind"], "image");
    assert_eq!(json["duration_ms"], 0);
}

#[test]
fn item_with_schema_above_supported_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    let other_png = {
        let mut bytes = Vec::new();
        PngEncoder::new(&mut bytes)
            .write_image(&[200u8, 10, 10, 255], 1, 1, ExtendedColorType::Rgba8)
            .unwrap();
        bytes
    };
    let report = backend
        .import(
            vec![
                ImportSource::Bytes {
                    bytes: png_bytes(),
                    filename: "图.png".to_string(),
                },
                ImportSource::Bytes {
                    bytes: other_png,
                    filename: "另一张.png".to_string(),
                },
            ],
            &mut |_| {},
        )
        .unwrap();
    let id = report.imported_ids[0].clone();
    let dir = &item_dirs(&library)
        .into_iter()
        .find(|dir| read_json(dir)["id"] == serde_json::json!(id))
        .unwrap();
    let mut json = read_json(dir);
    json["schema_version"] = serde_json::json!(3);
    fs::write(
        dir.join("item.json"),
        serde_json::to_vec_pretty(&json).unwrap(),
    )
    .unwrap();

    assert!(matches!(backend.item(&id), Err(CoreError::Unsupported(_))));
    let mut last_failed = 0;
    backend
        .rescan(&mut |progress| last_failed = progress.failed)
        .unwrap();
    assert_eq!(last_failed, 1, "高版本条目应在重建时被拒读");
    assert_eq!(backend.counts().unwrap().all, 1);
}

#[test]
fn webm_and_mkv_report_clear_reason() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    let webm = tmp.path().join("clip.webm");
    let mkv = tmp.path().join("clip.mkv");
    fs::write(&webm, b"\x1a\x45\xdf\xa3 not really webm").unwrap();
    fs::write(&mkv, b"\x1a\x45\xdf\xa3 not really mkv").unwrap();

    let report = import_paths(&backend, vec![webm, mkv]);
    assert_eq!(report.imported, 0);
    assert_eq!(report.failed.len(), 2);
    for (name, reason) in &report.failed {
        assert!(reason.contains("暂不支持"), "{name}: {reason}");
        assert!(reason.contains("mp4"), "{name}: {reason}");
        assert!(!reason.contains("图片格式"), "{name}: {reason}");
    }
    assert!(report.failed[0].1.contains("webm"));
    assert!(report.failed[1].1.contains("mkv"));
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
#[test]
fn video_import_is_unsupported_on_this_platform() {
    let tmp = tempfile::tempdir().unwrap();
    let library = tmp.path().join("lib");
    let backend = Fullfold::open(&library).unwrap();
    let report = import_paths(&backend, vec![fixture("sample.mp4")]);
    assert_eq!(report.imported, 0);
    assert!(report.failed[0].1.contains("此平台暂不支持视频导入"));
    assert!(staging_is_empty(&library));
}
