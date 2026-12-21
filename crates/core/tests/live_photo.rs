//! 实况照片（Live Photo）数据模型、导入合并、配对与旧数据迁移回归。

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};

use fullfold_core::{
    Backend, CaptureImage, CaptureKind, CapturePayload, CaptureSource, Filter, Fullfold, ImageNote,
    ImportSource, ItemKind, Patch, Sort, VideoNote, MAX_LIVE_VIDEO_BYTES,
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

    // 伴生视频路径不存在：静态图仍入库，但必须明确回报伴生视频部分失败，不显示 Live。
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
    assert_eq!(report.failed.len(), 1, "failed={:?}", report.failed);
    assert!(
        report.failed[0].1.contains("实况伴生视频未保存"),
        "failed={:?}",
        report.failed
    );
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
    assert!(
        report
            .failed
            .iter()
            .any(|(url, reason)| url == "https://example.com/static.png"
                && reason.contains("实况伴生视频未保存")),
        "伴生视频失败必须作为部分失败可见：{:?}",
        report.failed
    );
    let page = lib.query(&Filter::default(), Sort::AddedDesc, 0, 10).unwrap();
    assert_eq!(page.total, 1);
    assert!(!page.items[0].is_live_photo);
    assert!(page.items[0].live_photo_video.is_none());

    // 同一张静态图重试时带上有效伴生视频：命中去重并原地补齐实况媒体，不新增条目。
    let retry = CapturePayload {
        kind: CaptureKind::Images,
        source: CaptureSource::default(),
        images: vec![CaptureImage {
            url: "https://example.com/static.png".into(),
            data_base64: Some(format!("data:image/png;base64,{}", base64(&png_bytes))),
            live_video_data_base64: Some(format!(
                "data:video/quicktime;base64,{}",
                base64(b"RETRY-LIVE-MOV")
            )),
            ..Default::default()
        }],
        ..Default::default()
    };
    let report = lib.save_capture(&retry, &mut |_| {}).unwrap();
    assert_eq!(report.duplicates, 1);
    assert!(report.failed.is_empty(), "failed={:?}", report.failed);
    let page = lib.query(&Filter::default(), Sort::AddedDesc, 0, 10).unwrap();
    assert_eq!(page.total, 1, "重试补齐伴生视频不得新建条目");
    assert!(page.items[0].is_live_photo);
    assert_eq!(page.items[0].live_photo_video.as_deref(), Some("files/live.mov"));
    let item = lib.item(&page.items[0].id).unwrap();
    let dir = item_dir_of(&lib.original_path(&item.id).unwrap());
    assert_eq!(fs::read(dir.join("files/live.mov")).unwrap(), b"RETRY-LIVE-MOV");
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

fn item_dir_of(original: &Path) -> PathBuf {
    original.parent().unwrap().parent().unwrap().to_path_buf()
}

struct LegacyPair {
    image_id: String,
    video_id: String,
    image_dir: PathBuf,
    video_dir: PathBuf,
}

fn seed_legacy_split_pair(root: &Path) -> LegacyPair {
    let video_src = root.with_extension("paired.mov");
    write_mov(&video_src, b"LEGACY-LIVE-MOV");
    let lib = Fullfold::open(root).unwrap();
    let source = "apple-photo://LEGACY/PARTIAL/L0/001";
    let image = lib
        .import(
            vec![ImportSource::Bytes {
                bytes: png([30, 120, 210, 255]),
                filename: "IMG_PARTIAL.jpg".into(),
            }
            .with_source_path(source)],
            &mut |_| {},
        )
        .unwrap();
    let video = lib
        .import(
            vec![ImportSource::LocalVideo {
                path: video_src,
                filename: "IMG_PARTIAL.mov".into(),
                poster: None,
                duration_ms: 2400,
                width: 1920,
                height: 1080,
            }
            .with_source_path(format!("{source}#live-video"))],
            &mut |_| {},
        )
        .unwrap();
    let image_id = image.imported_ids[0].clone();
    let video_id = video.imported_ids[0].clone();
    let image_dir = item_dir_of(&lib.original_path(&image_id).unwrap());
    let video_dir = item_dir_of(&lib.original_path(&video_id).unwrap());
    drop(lib);
    LegacyPair {
        image_id,
        video_id,
        image_dir,
        video_dir,
    }
}

fn mark_image_live(item_dir: &Path, video_rel: &str, companion: &[u8]) {
    let item_path = item_dir.join("item.json");
    let mut item: serde_json::Value =
        serde_json::from_slice(&fs::read(&item_path).unwrap()).unwrap();
    item["is_live_photo"] = serde_json::Value::Bool(true);
    item["live_photo_video"] = serde_json::Value::String(video_rel.to_string());
    fs::write(&item_path, serde_json::to_vec_pretty(&item).unwrap()).unwrap();
    if let Some(parent) = item_dir.join(video_rel).parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(item_dir.join(video_rel), companion).unwrap();
}

#[test]
fn legacy_split_live_video_over_24mb_keeps_library_open_and_data_intact() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("lib");
    let pair = seed_legacy_split_pair(&root);
    let legacy_video = pair.video_dir.join("files/original.mov");
    {
        let file = fs::OpenOptions::new()
            .write(true)
            .open(&legacy_video)
            .unwrap();
        file.set_len(MAX_LIVE_VIDEO_BYTES + 1).unwrap();
    }
    let image_before = fs::read(pair.image_dir.join("item.json")).unwrap();
    let video_before = fs::read(pair.video_dir.join("item.json")).unwrap();

    // 旧库中已有 >24MB 的 legacy #live-video：打开必须成功，且不丢数据、不破坏旧格式。
    let lib = Fullfold::open(&root).unwrap();
    let page = lib.query(&Filter::default(), Sort::AddedDesc, 0, 10).unwrap();
    assert_eq!(page.total, 2, "超限旧条目应保持拆分可读，而不是被删除/合并丢失");
    let image = lib.item(&pair.image_id).unwrap();
    assert!(!image.is_live_photo, "跳过迁移不得把静态图标成完整实况");
    assert!(image.live_photo_video.is_none());
    let video = lib.item(&pair.video_id).unwrap();
    assert_eq!(video.kind, ItemKind::Video);
    assert_eq!(fs::metadata(&legacy_video).unwrap().len(), MAX_LIVE_VIDEO_BYTES + 1);
    assert_eq!(fs::read(pair.image_dir.join("item.json")).unwrap(), image_before);
    assert_eq!(fs::read(pair.video_dir.join("item.json")).unwrap(), video_before);
    assert!(pair.video_dir.is_dir(), "旧视频目录必须原样保留");
    let backups = root.join(".fullfold/backups");
    let has_migration_backup = fs::read_dir(&backups)
        .map(|entries| {
            entries.flatten().any(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("live-photo-migration-")
            })
        })
        .unwrap_or(false);
    assert!(!has_migration_backup, "跳过迁移不应移动旧条目或写迁移记录");
    drop(lib);

    // 第二次打开仍稳定成功，不因同一超限遗留反复失败。
    let reopened = Fullfold::open(&root).unwrap();
    assert_eq!(reopened.query(&Filter::default(), Sort::AddedDesc, 0, 10).unwrap().total, 2);
    assert_eq!(fs::metadata(&legacy_video).unwrap().len(), MAX_LIVE_VIDEO_BYTES + 1);
}

#[test]
fn legacy_migration_cleans_old_video_after_item_json_was_already_live() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("lib");
    let pair = seed_legacy_split_pair(&root);
    // 模拟已写完 item.json（静态图已标记 live）但尚未删除旧视频条目 / 重建索引时崩溃。
    mark_image_live(&pair.image_dir, "files/live.mov", b"LEGACY-LIVE-MOV");

    let lib = Fullfold::open(&root).unwrap();
    let page = lib.query(&Filter::default(), Sort::AddedDesc, 0, 10).unwrap();
    assert_eq!(page.total, 1, "陈旧旧视频索引行必须随重建清除");
    assert!(page.items[0].is_live_photo, "摘要索引需同步为 live");
    assert_eq!(page.items[0].live_photo_video.as_deref(), Some("files/live.mov"));
    assert!(lib.item(&pair.video_id).is_err());
    assert!(lib.item(&pair.image_id).unwrap().is_live_photo);
    assert!(!pair.video_dir.exists(), "残留旧 #live-video 目录应在自愈时移除");
    assert_eq!(
        fs::read(pair.image_dir.join("files/live.mov")).unwrap(),
        b"LEGACY-LIVE-MOV"
    );
}

#[test]
fn legacy_migration_rebuilds_stale_index_even_when_old_video_dir_is_gone() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("lib");
    let pair = seed_legacy_split_pair(&root);
    mark_image_live(&pair.image_dir, "files/live.mov", b"LEGACY-LIVE-MOV");
    fs::remove_dir_all(&pair.video_dir).unwrap();

    // 索引仍保留旧视频行且图片摘要 is_live_photo=false，目录已无旧视频：必须触发重建自愈。
    let lib = Fullfold::open(&root).unwrap();
    let page = lib.query(&Filter::default(), Sort::AddedDesc, 0, 10).unwrap();
    assert_eq!(page.total, 1);
    assert!(page.items[0].is_live_photo);
    assert_eq!(page.items[0].live_photo_video.as_deref(), Some("files/live.mov"));
    assert!(lib.item(&pair.video_id).is_err());
}

#[test]
fn legacy_migration_does_not_overwrite_different_existing_companion_file() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("lib");
    let pair = seed_legacy_split_pair(&root);
    // 上次写盘只留下未完成的伴生文件，但内容与旧视频不同：不得覆盖，安全顺延新文件名。
    fs::create_dir_all(pair.image_dir.join("files")).unwrap();
    fs::write(pair.image_dir.join("files/live.mov"), b"OTHER-EXISTING-DATA").unwrap();

    let lib = Fullfold::open(&root).unwrap();
    let item = lib.item(&pair.image_id).unwrap();
    assert!(item.is_live_photo);
    assert_eq!(item.live_photo_video.as_deref(), Some("files/live-2.mov"));
    assert_eq!(
        fs::read(pair.image_dir.join("files/live.mov")).unwrap(),
        b"OTHER-EXISTING-DATA",
        "既有的不同伴生文件必须原样保留"
    );
    assert_eq!(
        fs::read(pair.image_dir.join("files/live-2.mov")).unwrap(),
        b"LEGACY-LIVE-MOV"
    );
    assert!(lib.item(&pair.video_id).is_err());
    assert!(!pair.video_dir.exists());
    let page = lib.query(&Filter::default(), Sort::AddedDesc, 0, 10).unwrap();
    assert_eq!(page.total, 1);
    assert!(page.items[0].is_live_photo);
}

#[test]
fn legacy_split_migration_preserves_all_notes_video_variants_and_recovery_record() {
    let tmp = TempDir::new().unwrap();
    let root = tmp.path().join("lib");
    let source = "apple-photo://LEGACY/NOTES/L0/001";
    let video_a = tmp.path().join("a.mov");
    let video_b = tmp.path().join("b.mov");
    write_mov(&video_a, b"LEGACY-MOV-A");
    write_mov(&video_b, b"LEGACY-MOV-B-DIFFERENT");

    let (image_id, video_a_id, video_b_id) = {
        let lib = Fullfold::open(&root).unwrap();
        let image = lib
            .import(
                vec![ImportSource::Bytes {
                    bytes: png([10, 20, 30, 255]),
                    filename: "IMG_NOTES.jpg".into(),
                }
                .with_source_path(source)],
                &mut |_| {},
            )
            .unwrap();
        let image_id = image.imported_ids[0].clone();
        lib.patch(
            &image_id,
            &Patch {
                note: Some("图片备注".into()),
                image_notes: Some(vec![ImageNote {
                    id: "mn_img".into(),
                    x: 0.5,
                    y: 0.5,
                    text: "图片上的标注".into(),
                    created_at: 1,
                    updated_at: 0,
                }]),
                ..Default::default()
            },
        )
        .unwrap();
        let video_a_item = lib
            .import(
                vec![ImportSource::LocalVideo {
                    path: video_a.clone(),
                    filename: "IMG_NOTES.mov".into(),
                    poster: None,
                    duration_ms: 1200,
                    width: 640,
                    height: 480,
                }
                .with_source_path(format!("{source}#live-video"))],
                &mut |_| {},
            )
            .unwrap();
        let video_a_id = video_a_item.imported_ids[0].clone();
        lib.patch(
            &video_a_id,
            &Patch {
                note: Some("视频备注一".into()),
                video_notes: Some(vec![VideoNote {
                    id: "mn_vid_a".into(),
                    video_id: "v0".into(),
                    at_ms: 100,
                    text: "视频一笔记".into(),
                    created_at: 1,
                    updated_at: 0,
                }]),
                ..Default::default()
            },
        )
        .unwrap();
        let video_b_item = lib
            .import(
                vec![ImportSource::LocalVideo {
                    path: video_b.clone(),
                    filename: "IMG_NOTES-2.mov".into(),
                    poster: None,
                    duration_ms: 2400,
                    width: 640,
                    height: 480,
                }
                .with_source_path(format!("{source}#live-video"))],
                &mut |_| {},
            )
            .unwrap();
        let video_b_id = video_b_item.imported_ids[0].clone();
        lib.patch(
            &video_b_id,
            &Patch {
                note: Some("视频备注二".into()),
                video_notes: Some(vec![VideoNote {
                    id: "mn_vid_b".into(),
                    video_id: "v0".into(),
                    at_ms: 200,
                    text: "视频二笔记".into(),
                    created_at: 2,
                    updated_at: 0,
                }]),
                ..Default::default()
            },
        )
        .unwrap();
        (image_id, video_a_id, video_b_id)
    };

    let lib = Fullfold::open(&root).unwrap();
    let page = lib.query(&Filter::default(), Sort::AddedDesc, 0, 20).unwrap();
    assert_eq!(page.total, 1, "两条旧视频都应合并且不丢数据");
    let live = lib.item(&image_id).unwrap();
    assert!(live.is_live_photo);
    let note = live.note.clone();
    assert!(note.contains("图片备注"), "{note}");
    assert!(note.contains("视频备注一"), "旧视频备注不能丢：{note}");
    assert!(note.contains("视频备注二"), "多条旧视频备注不能丢：{note}");
    assert_eq!(
        live.image_notes.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(),
        vec!["图片上的标注"]
    );
    assert!(live.video_notes.iter().any(|n| n.text == "视频一笔记"));
    assert!(live.video_notes.iter().any(|n| n.text == "视频二笔记"));
    let dir = item_dir_of(&lib.original_path(&image_id).unwrap());
    assert!(dir.join("files/live.mov").is_file());
    let recovered = root.join(".fullfold/backups");
    let recovery_dir = fs::read_dir(&recovered)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("live-photo-migration-"))
        })
        .expect("应建立完整的可恢复区");
    let record: serde_json::Value =
        serde_json::from_slice(&fs::read(recovery_dir.join("record.json")).unwrap()).unwrap();
    let conflicts = record["entries"][0]["conflicts"].as_array().unwrap();
    assert!(
        conflicts.iter().any(|value| value.as_str().unwrap_or("").contains("字节与伴生版本不同")),
        "不同字节的旧视频必须记为冲突：{record}"
    );
    for (id, expected) in [(&video_a_id, b"LEGACY-MOV-A".as_slice()), (&video_b_id, b"LEGACY-MOV-B-DIFFERENT".as_slice())] {
        let moved = recovery_dir.join("legacy").join(id);
        assert!(moved.join("item.json").is_file(), "旧条目 JSON 必须完整保留：{}", moved.display());
        assert_eq!(fs::read(moved.join("files/original.mov")).unwrap(), expected);
    }
    assert_eq!(
        fs::read(dir.join("files/live.mov")).unwrap(),
        b"LEGACY-MOV-A",
        "伴生视频取第一条可用旧视频"
    );
}

#[test]
fn local_duplicate_static_image_upgrades_to_live_with_companion_video() {
    let tmp = TempDir::new().unwrap();
    let lib = Fullfold::open(tmp.path().join("lib")).unwrap();
    let png_bytes = png([44, 55, 66, 255]);
    let first = lib
        .import(
            vec![ImportSource::Bytes {
                bytes: png_bytes.clone(),
                filename: "dup.png".into(),
            }],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(first.imported, 1);
    let image_id = first.imported_ids[0].clone();

    let mov = tmp.path().join("dup.mov");
    write_mov(&mov, b"DUP-LIVE-MOV");
    let second = lib
        .import(
            vec![ImportSource::Bytes {
                bytes: png_bytes,
                filename: "dup.png".into(),
            }
            .with_live_video(mov, "dup.mov")],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(second.imported, 0);
    assert_eq!(second.duplicates, 1);
    assert!(second.failed.is_empty(), "failed={:?}", second.failed);
    let page = lib.query(&Filter::default(), Sort::AddedDesc, 0, 10).unwrap();
    assert_eq!(page.total, 1);
    assert!(page.items[0].is_live_photo, "索引摘要必须同步升级为 live");
    assert_eq!(page.items[0].live_photo_video.as_deref(), Some("files/live.mov"));
    let dir = item_dir_of(&lib.original_path(&image_id).unwrap());
    assert_eq!(fs::read(dir.join("files/live.mov")).unwrap(), b"DUP-LIVE-MOV");
}

#[test]
fn capture_duplicate_static_image_upgrades_to_live_and_merges_metadata() {
    let tmp = TempDir::new().unwrap();
    let lib = Fullfold::open(tmp.path().join("lib")).unwrap();
    let png_bytes = png([12, 34, 56, 255]);
    let base_payload = |live: bool| CapturePayload {
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: "https://www.xiaohongshu.com/explore/dup-live".into(),
            title: "重复实况".into(),
            site: "xiaohongshu.com".into(),
            ..Default::default()
        },
        images: vec![CaptureImage {
            url: "https://example.com/dup-live.png".into(),
            alt: "重复实况".into(),
            caption: String::new(),
            data_base64: Some(format!("data:image/png;base64,{}", base64(&png_bytes))),
            live_video_data_base64: live.then(|| {
                format!(
                    "data:video/quicktime;base64,{}",
                    base64(b"CAPTURE-DUP-MOV")
                )
            }),
            ..Default::default()
        }],
        tags: if live { vec!["live-tag".into()] } else { Vec::new() },
        note: if live { "升级后的备注".into() } else { String::new() },
        ..Default::default()
    };
    let first = lib.save_capture(&base_payload(false), &mut |_| {}).unwrap();
    assert_eq!(first.accepted, 1);
    let image_id = first.items[0].clone();

    let second = lib.save_capture(&base_payload(true), &mut |_| {}).unwrap();
    assert_eq!(second.accepted, 0);
    assert_eq!(second.duplicates, 1);
    assert!(second.failed.is_empty(), "failed={:?}", second.failed);
    let page = lib.query(&Filter::default(), Sort::AddedDesc, 0, 10).unwrap();
    assert_eq!(page.total, 1);
    assert!(page.items[0].is_live_photo);
    assert_eq!(page.items[0].live_photo_video.as_deref(), Some("files/live.mov"));
    let item = lib.item(&image_id).unwrap();
    assert!(item.tags.contains(&"live-tag".to_string()));
    assert_eq!(item.note, "升级后的备注");
    let dir = item_dir_of(&lib.original_path(&image_id).unwrap());
    assert_eq!(
        fs::read(dir.join("files/live.mov")).unwrap(),
        b"CAPTURE-DUP-MOV"
    );
}

#[test]
fn local_live_video_over_24mb_degrades_to_static_without_reading_all_bytes() {
    let tmp = TempDir::new().unwrap();
    let lib = Fullfold::open(tmp.path().join("lib")).unwrap();
    let mov = tmp.path().join("huge.mov");
    {
        let file = fs::File::create(&mov).unwrap();
        file.set_len(MAX_LIVE_VIDEO_BYTES + 1).unwrap();
    }
    let report = lib
        .import(
            vec![ImportSource::Bytes {
                bytes: png([9, 8, 7, 255]),
                filename: "huge-live.png".into(),
            }
            .with_live_video(mov, "huge.mov")],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(report.imported, 1);
    assert_eq!(report.failed.len(), 1, "超限必须上报部分失败：{:?}", report.failed);
    assert!(
        report.failed[0].1.contains("实况伴生视频未保存")
            && report.failed[0].1.contains("上限"),
        "failed={:?}",
        report.failed
    );
    let page = lib.query(&Filter::default(), Sort::AddedDesc, 0, 10).unwrap();
    assert_eq!(page.total, 1);
    assert!(!page.items[0].is_live_photo, "超限伴生视频只能保留静态图，不得标记完整实况");
    assert!(page.items[0].live_photo_video.is_none());
    let dir = item_dir_of(&lib.original_path(&page.items[0].id).unwrap());
    let has_live = fs::read_dir(dir.join("files"))
        .unwrap()
        .filter_map(|entry| entry.ok())
        .any(|entry| entry.file_name().to_string_lossy().starts_with("live."));
    assert!(!has_live, "超限视频不得落盘为 files/live.*");
}

#[test]
fn live_companion_save_failure_reports_partial_failure_and_keeps_static_unmarked() {
    let tmp = TempDir::new().unwrap();
    let lib = Fullfold::open(tmp.path().join("lib")).unwrap();
    let png_bytes = png([31, 41, 59, 255]);
    let first = lib
        .import(
            vec![ImportSource::Bytes {
                bytes: png_bytes.clone(),
                filename: "dup-fail.png".into(),
            }],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(first.imported, 1);
    let image_id = first.imported_ids[0].clone();
    let dir = item_dir_of(&lib.original_path(&image_id).unwrap());
    // 用同名目录占住目标位置，令伴生视频原子改名落盘必然失败。
    fs::create_dir_all(dir.join("files/live.mov")).unwrap();

    let mov = tmp.path().join("valid.mov");
    write_mov(&mov, b"VALID-LIVE-MOV");
    let second = lib
        .import(
            vec![ImportSource::Bytes {
                bytes: png_bytes,
                filename: "dup-fail.png".into(),
            }
            .with_live_video(mov, "dup-fail.mov")],
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(second.duplicates, 1);
    assert_eq!(second.imported, 0);
    assert_eq!(second.failed.len(), 1, "落盘失败必须作为部分失败上报：{:?}", second.failed);
    assert!(
        second.failed[0].1.contains("实况伴生视频未保存"),
        "failed={:?}",
        second.failed
    );
    let item = lib.item(&image_id).unwrap();
    assert!(!item.is_live_photo, "保存失败不得把半成品标成完整实况");
    assert!(item.live_photo_video.is_none());
    assert!(dir.join("files/live.mov").is_dir(), "失败不得破坏已存在目标");
    let page = lib.query(&Filter::default(), Sort::AddedDesc, 0, 10).unwrap();
    assert_eq!(page.total, 1);
    assert!(!page.items[0].is_live_photo);
    assert!(page.items[0].live_photo_video.is_none());
}

fn serve_once(status: &str, content_type: &str, body: Vec<u8>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let status = status.to_string();
    let content_type = content_type.to_string();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut request = [0u8; 2048];
            let _ = stream.read(&mut request);
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
            let _ = stream.flush();
        }
    });
    format!("http://{addr}/live.mov")
}

fn capture_live_url(live_url: &str) -> CapturePayload {
    CapturePayload {
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: "https://example.com/page".into(),
            title: "直链实况".into(),
            ..Default::default()
        },
        images: vec![CaptureImage {
            url: "https://example.com/static.png".into(),
            alt: "直链实况".into(),
            data_base64: Some(format!(
                "data:image/png;base64,{}",
                base64(&png([66, 77, 88, 255]))
            )),
            live_video_url: Some(live_url.to_string()),
            ..Default::default()
        }],
        ..Default::default()
    }
}

#[test]
fn capture_direct_live_video_rejects_200_html_and_non_video_responses() {
    for (content_type, body) in [
        ("text/html; charset=utf-8", b"<!DOCTYPE html><html>login</html>".to_vec()),
        (
            "application/octet-stream",
            b"<html><body>not a video</body></html>".to_vec(),
        ),
        ("application/json", br#"{"error":"expired"}"#.to_vec()),
    ] {
        let tmp = TempDir::new().unwrap();
        let lib = Fullfold::open(tmp.path().join("lib")).unwrap();
        let url = serve_once("200 OK", content_type, body);
        let report = lib.save_capture(&capture_live_url(&url), &mut |_| {}).unwrap();
        assert_eq!(report.accepted, 1, "静态图必须保留：failed={:?}", report.failed);
        let page = lib.query(&Filter::default(), Sort::AddedDesc, 0, 10).unwrap();
        assert_eq!(page.total, 1);
        assert!(!page.items[0].is_live_photo, "坏响应 {content_type} 不得入库为 live");
        let dir = item_dir_of(&lib.original_path(&page.items[0].id).unwrap());
        let has_live = fs::read_dir(dir.join("files"))
            .unwrap()
            .filter_map(|entry| entry.ok())
            .any(|entry| entry.file_name().to_string_lossy().starts_with("live."));
        assert!(!has_live, "坏响应不得落盘 live.mov");
    }
}

#[test]
fn capture_direct_live_video_accepts_valid_video_container() {
    let tmp = TempDir::new().unwrap();
    let lib = Fullfold::open(tmp.path().join("lib")).unwrap();
    let mut body = vec![0, 0, 0, 20];
    body.extend_from_slice(b"ftypqt  ");
    body.extend_from_slice(&[0, 0, 0, 0]);
    body.extend_from_slice(b"qt  ");
    body.extend_from_slice(b"valid-live-moov");
    let url = serve_once("200 OK", "video/quicktime", body);
    let report = lib.save_capture(&capture_live_url(&url), &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1, "failed={:?}", report.failed);
    let page = lib.query(&Filter::default(), Sort::AddedDesc, 0, 10).unwrap();
    assert!(page.items[0].is_live_photo);
    assert_eq!(page.items[0].live_photo_video.as_deref(), Some("files/live.mov"));
    let dir = item_dir_of(&lib.original_path(&page.items[0].id).unwrap());
    assert!(dir.join("files/live.mov").is_file());
}
