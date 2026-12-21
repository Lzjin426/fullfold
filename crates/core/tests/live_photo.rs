//! 实况照片（Live Photo）数据模型、导入合并、配对与旧数据迁移回归。

use std::fs;
use std::path::Path;

use fullfold_core::{
    Backend, CaptureImage, CaptureKind, CapturePayload, CaptureSource, Filter, Fullfold, ImportSource,
    ItemKind, Sort,
};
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

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn write_mov(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

#[test]
fn local_same_stem_image_and_mov_become_one_live_photo() {
    let tmp = TempDir::new().unwrap();
    let lib = Fullfold::open(tmp.path().join("lib")).unwrap();
    let src = tmp.path().join("photos");
    fs::create_dir_all(&src).unwrap();
    let image = src.join("IMG_1001.png");
    fs::write(&image, png([10, 20, 30, 255])).unwrap();
    let mov = src.join("IMG_1001.mov");
    write_mov(&mov, b"FAKE-MOV-DATA");
    let other = src.join("plain.png");
    fs::write(&other, png([200, 100, 50, 255])).unwrap();

    let report = lib
        .import(vec![ImportSource::Paths(vec![src])], &mut |_| {})
        .unwrap();
    assert_eq!(report.imported, 2, "failed={:?}", report.failed);
    assert!(report.failed.is_empty());

    let page = lib.query(&Filter::default(), Sort::TitleAsc, 0, 20).unwrap();
    assert_eq!(page.total, 2, "伴生 MOV 不得成为第二条素材");
    let live = page
        .items
        .iter()
        .find(|item| item.title == "IMG_1001")
        .expect("图片条目应在");
    assert!(live.is_live_photo);
    assert_eq!(live.live_photo_video.as_deref(), Some("files/live.mov"));
    let item = lib.item(&live.id).unwrap();
    assert!(item.is_live_photo);
    assert_eq!(item.kind, ItemKind::Image);
    assert_eq!(item.live_photo_video.as_deref(), Some("files/live.mov"));
    let dir = lib.original_path(&live.id).unwrap().parent().unwrap().parent().unwrap().to_path_buf();
    assert_eq!(fs::read(dir.join("files/live.mov")).unwrap(), b"FAKE-MOV-DATA");

    let plain = page.items.iter().find(|item| item.title == "plain").unwrap();
    assert!(!plain.is_live_photo);
    assert!(plain.live_photo_video.is_none());
}

#[test]
fn lone_ordinary_video_and_missing_companion_stay_unchanged() {
    let tmp = TempDir::new().unwrap();
    let lib = Fullfold::open(tmp.path().join("lib")).unwrap();
    let src = tmp.path().join("src");
    let image_path = src.join("still.png");
    fs::create_dir_all(&src).unwrap();
    fs::write(&image_path, png([1, 2, 3, 255])).unwrap();
    let mov = src.join("clip.mov");
    write_mov(&mov, b"ORDINARY-VIDEO");

    // 伴生视频路径不存在：静默降级为普通静态图，不显示 Live。
    let report = lib
        .import(
            vec![ImportSource::Bytes {
                bytes: png([4, 5, 6, 255]),
                filename: "no-live.png".into(),
            }
            .with_live_video(src.join("missing.mov"), "missing.mov")],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(report.imported, 1);
    let page = lib.query(&Filter::default(), Sort::AddedDesc, 0, 10).unwrap();
    assert_eq!(page.items.len(), 1);
    assert!(!page.items[0].is_live_photo);
    assert!(page.items[0].live_photo_video.is_none());

    // 普通视频（无同 stem 图片）仍是独立视频素材。
    let report = lib
        .import(vec![ImportSource::Paths(vec![mov])], &mut |_| {})
        .unwrap();
    assert_eq!(report.imported, 1);
    let page = lib.query(&Filter::default(), Sort::AddedDesc, 0, 10).unwrap();
    let video = page.items.iter().find(|item| item.kind == ItemKind::Video).unwrap();
    assert!(!video.is_live_photo);
}

#[test]
fn capture_image_with_live_video_bytes_becomes_one_live_photo() {
    let tmp = TempDir::new().unwrap();
    let lib = Fullfold::open(tmp.path().join("lib")).unwrap();
    let png_bytes = png([90, 40, 10, 255]);
    let payload = CapturePayload {
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: "https://www.xiaohongshu.com/explore/example".into(),
            title: "实况笔记".into(),
            site: "xiaohongshu.com".into(),
            ..Default::default()
        },
        images: vec![CaptureImage {
            url: "https://example.com/live.png".into(),
            alt: "实况图片".into(),
            caption: String::new(),
            width: 4,
            height: 4,
            role: "cover".into(),
            data_base64: Some(format!("data:image/png;base64,{}", base64(&png_bytes))),
            live_video_url: Some("https://example.com/live.mov".into()),
            live_video_data_base64: Some(format!(
                "data:video/quicktime;base64,{}",
                base64(b"XHS-LIVE-MOV")
            )),
            ..Default::default()
        }],
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1, "failed={:?}", report.failed);
    let page = lib.query(&Filter::default(), Sort::AddedDesc, 0, 10).unwrap();
    assert_eq!(page.total, 1);
    assert!(page.items[0].is_live_photo);
    assert_eq!(page.items[0].live_photo_video.as_deref(), Some("files/live.mov"));
    let item = lib.item(&page.items[0].id).unwrap();
    assert_eq!(item.kind, ItemKind::Image);
    assert!(item.is_live_photo);
    let dir = lib.original_path(&item.id).unwrap().parent().unwrap().parent().unwrap().to_path_buf();
    assert_eq!(fs::read(dir.join("files/live.mov")).unwrap(), b"XHS-LIVE-MOV");
}

#[test]
fn capture_image_with_broken_live_video_degrades_to_static() {
    let tmp = TempDir::new().unwrap();
    let lib = Fullfold::open(tmp.path().join("lib")).unwrap();
    let png_bytes = png([7, 8, 9, 255]);
    let payload = CapturePayload {
        kind: CaptureKind::Images,
        source: CaptureSource::default(),
        images: vec![CaptureImage {
            url: "https://example.com/static.png".into(),
            data_base64: Some(format!("data:image/png;base64,{}", base64(&png_bytes))),
            live_video_data_base64: Some("!!!not-base64!!!".into()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let page = lib.query(&Filter::default(), Sort::AddedDesc, 0, 10).unwrap();
    assert_eq!(page.total, 1);
    assert!(!page.items[0].is_live_photo);
    assert!(page.items[0].live_photo_video.is_none());
}

#[test]
fn legacy_split_live_items_merge_on_open_and_backup_index() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("lib");
    let video_src = tmp.path().join("paired.mov");
    write_mov(&video_src, b"LEGACY-LIVE-MOV");

    let (image_id, video_id, ordinary_id) = {
        let lib = Fullfold::open(&root).unwrap();
        let source = "apple-photo://LEGACY/UUID/L0/001";
        let image = lib
            .import(
                vec![ImportSource::Bytes {
                    bytes: png([30, 120, 210, 255]),
                    filename: "IMG_8899.jpg".into(),
                }
                .with_source_path(source)],
                &mut |_| {},
            )
            .unwrap();
        let video = lib
            .import(
                vec![ImportSource::LocalVideo {
                    path: video_src.clone(),
                    filename: "IMG_8899.mov".into(),
                    poster: None,
                    duration_ms: 2400,
                    width: 1920,
                    height: 1080,
                }
                .with_source_path(format!("{source}#live-video"))],
                &mut |_| {},
            )
            .unwrap();
        let ordinary = lib
            .import(
                vec![ImportSource::Bytes {
                    bytes: png([1, 200, 3, 255]),
                    filename: "ordinary.png".into(),
                }],
                &mut |_| {},
            )
            .unwrap();
        (
            image.imported_ids[0].clone(),
            video.imported_ids[0].clone(),
            ordinary.imported_ids[0].clone(),
        )
    };

    // 重新打开：自动合并为一条实况，伴生视频移入静态图条目，旧视频条目移除。
    let lib = Fullfold::open(&root).unwrap();
    let page = lib.query(&Filter::default(), Sort::AddedDesc, 0, 20).unwrap();
    assert_eq!(page.total, 2, "旧拆分应合并为 1 条实况 + 1 条普通图");
    let live = lib.item(&image_id).unwrap();
    assert_eq!(live.kind, ItemKind::Image);
    assert!(live.is_live_photo);
    assert_eq!(live.live_photo_video.as_deref(), Some("files/live.mov"));
    assert_eq!(live.source_path.as_deref(), Some("apple-photo://LEGACY/UUID/L0/001"));
    assert!(lib.item(&video_id).is_err(), "旧伴生视频条目应被合并移除");
    let ordinary = lib.item(&ordinary_id).unwrap();
    assert!(!ordinary.is_live_photo);
    let live_dir = lib.original_path(&image_id).unwrap().parent().unwrap().parent().unwrap().to_path_buf();
    assert_eq!(fs::read(live_dir.join("files/live.mov")).unwrap(), b"LEGACY-LIVE-MOV");
    let backups = root.join(".fullfold/backups");
    let backup_count = fs::read_dir(&backups)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("index-before-live-photo-merge-"))
        .count();
    assert!(backup_count >= 1, "迁移前必须自动备份索引");
    drop(lib);

    // 再次打开幂等：不会重复或再次改动。
    let lib = Fullfold::open(&root).unwrap();
    let page = lib.query(&Filter::default(), Sort::AddedDesc, 0, 20).unwrap();
    assert_eq!(page.total, 2);
    let live = lib.item(&image_id).unwrap();
    assert!(live.is_live_photo);
}

#[test]
fn same_stem_mp4_and_mov_are_not_mistaken_for_image_live_pair() {
    let tmp = TempDir::new().unwrap();
    let lib = Fullfold::open(tmp.path().join("lib")).unwrap();
    let src = tmp.path().join("videos");
    fs::create_dir_all(&src).unwrap();
    write_mov(&src.join("clip.mp4"), b"MP4-DATA");
    write_mov(&src.join("clip.mov"), b"MOV-DATA");
    let report = lib
        .import(vec![ImportSource::Paths(vec![src])], &mut |_| {})
        .unwrap();
    assert_eq!(report.imported, 2, "failed={:?}", report.failed);
    let page = lib.query(&Filter::default(), Sort::TitleAsc, 0, 10).unwrap();
    assert_eq!(page.total, 2);
    assert!(page.items.iter().all(|item| item.kind == ItemKind::Video));
    assert!(page.items.iter().all(|item| !item.is_live_photo));
}

#[test]
fn missing_meta_with_partial_optional_columns_rebuilds_index() {
    // 两列必须分别存在：只缺其中一列且 meta 丢失时，索引也要整表重建，不能带病复用。
    for column in ["live_photo_video", "video_file"] {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().join("lib");
        let lib = Fullfold::open(&root).unwrap();
        let report = lib
            .import(
                vec![ImportSource::Bytes {
                    bytes: png([9, 8, 7, 255]),
                    filename: "partial-columns.png".into(),
                }],
                &mut |_| {},
            )
            .unwrap();
        let id = report.imported_ids[0].clone();
        drop(lib);

        let conn = rusqlite::Connection::open(root.join(".fullfold/index.db")).unwrap();
        conn.execute_batch(&format!(
            "ALTER TABLE items DROP COLUMN {column};
             DELETE FROM meta WHERE key='schema_version';"
        ))
        .unwrap();
        drop(conn);

        let reopened = Fullfold::open(&root).unwrap();
        let item = reopened.item(&id).unwrap();
        assert_eq!(item.id, id);
        assert_eq!(reopened.counts().unwrap().all, 1);
        drop(reopened);

        let conn = rusqlite::Connection::open(root.join(".fullfold/index.db")).unwrap();
        let restored: i64 = conn
            .query_row(
                &format!(
                    "SELECT COUNT(*) FROM pragma_table_info('items') WHERE name='{column}'"
                ),
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(restored, 1, "缺少 {column} 时索引必须重建补齐该列");
    }
}
