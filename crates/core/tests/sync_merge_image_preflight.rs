//! 合并预检：图片主文件缺失/截断/篡改必须阻止预览；正常图片/文章/视频（视频原件豁免）可合并。

use std::collections::BTreeMap;
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use fullfold_core::sync::{LocalDirStorage, SyncStorage};
use fullfold_core::{
    Backend, CaptureArticle, CaptureKind, CapturePayload, CaptureSource, Fullfold, ImportSource,
    ItemKind,
};
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};

fn png_bytes(seed: u8) -> Vec<u8> {
    let mut image = RgbaImage::new(8, 8);
    for (x, y, pixel) in image.enumerate_pixels_mut() {
        *pixel = Rgba([
            seed.wrapping_add(x as u8),
            seed.wrapping_add(y as u8 * 5),
            110,
            255,
        ]);
    }
    let mut buffer = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image)
        .write_to(&mut buffer, ImageFormat::Png)
        .unwrap();
    buffer.into_inner()
}

fn import_image(lib: &Fullfold, seed: u8) -> String {
    lib.import(
        vec![ImportSource::Bytes {
            bytes: png_bytes(seed),
            filename: format!("fixture-{seed}.png"),
        }],
        &mut |_| {},
    )
    .unwrap()
    .imported_ids[0]
        .clone()
}

fn create_article(lib: &Fullfold, title: &str, url: &str) -> String {
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: url.to_string(),
            title: title.to_string(),
            site: "example.test".to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: "# 正常文章\n\n正文内容".to_string(),
            html: "<!doctype html><html><body><p>正文内容</p></body></html>".to_string(),
            text: "正文内容".to_string(),
            reading_min: 1,
            template: None,
            chat: None,
            quote_avatars: Vec::new(),
            require_all_images: false,
        }),
        tags: vec!["merge-image".to_string()],
        note: "merge-image".to_string(),
        ..Default::default()
    };
    lib.save_capture(&payload, &mut |_| {})
        .unwrap()
        .items[0]
        .clone()
}

fn image_dir(lib: &Fullfold, id: &str) -> PathBuf {
    let original = lib.original_path(&id.to_string()).unwrap();
    original.parent().unwrap().parent().unwrap().to_path_buf()
}

fn snapshot_tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn visit(base: &Path, current: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(entries) = fs::read_dir(current) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                visit(base, &path, out);
            } else if path.is_file() {
                let rel = path
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    visit(root, root, &mut out);
    out
}

fn remote_fixture(root: &Path) -> LocalDirStorage {
    let remote = LocalDirStorage::new(root.join("remote"));
    let a = Fullfold::open_named(root.join("a"), Some("甲")).unwrap();
    a.sync_enable().unwrap();
    let _ = import_image(&a, 1);
    assert_eq!(a.sync_push(&remote).unwrap().changes, 1);
    remote
}

fn preview(
    lib: &Fullfold,
    remote: &LocalDirStorage,
    dest: &Path,
) -> fullfold_core::Result<fullfold_core::CloudSyncMergePreview> {
    let cancel = AtomicBool::new(false);
    lib.cloud_sync_merge_preview_with_storage(remote, dest, "合并", &cancel, &mut |_| {})
}

#[test]
fn merge_preview_rejects_missing_image_original_without_side_effects() {
    let root = tempfile::tempdir().unwrap();
    let remote = remote_fixture(root.path());
    let b_root = root.path().join("b");
    let b = Fullfold::open_named(&b_root, Some("乙")).unwrap();
    let id = import_image(&b, 2);
    let dir = image_dir(&b, &id);
    let original = dir.join("files/original.png");
    assert!(original.is_file());
    drop(b);
    fs::remove_file(&original).unwrap();

    let b = Fullfold::open(&b_root).unwrap();
    let source_before = snapshot_tree(&b_root);
    let remote_before = remote.list("").unwrap();
    let dest = root.path().join("dest-missing-original");
    let err = preview(&b, &remote, &dest).unwrap_err();
    let message = err.to_string();
    assert!(
        message.contains("图片条目") && message.contains("主文件"),
        "{message}"
    );
    assert!(!dest.exists(), "失败预览必须清理新建 staging");
    assert!(!dest.join(".fullfold/merge/plan.json").is_file());
    assert!(!dest.join(".fullfold/merge/ready.json").is_file());
    assert_eq!(snapshot_tree(&b_root), source_before, "失败预览不得改原图库");
    assert_eq!(remote.list("").unwrap(), remote_before, "失败预览不得写远端");
    assert!(b.item(&id).is_err() == false);
}

#[test]
fn merge_preview_rejects_truncated_tampered_or_empty_image_original() {
    let root = tempfile::tempdir().unwrap();
    let remote = remote_fixture(root.path());
    let b_root = root.path().join("b");
    let b = Fullfold::open_named(&b_root, Some("乙")).unwrap();
    let id = import_image(&b, 3);
    let dir = image_dir(&b, &id);
    let original = dir.join("files/original.png");
    let bytes = fs::read(&original).unwrap();
    drop(b);

    // 截断：字节数记录不一致。
    fs::write(&original, &bytes[..bytes.len() / 2]).unwrap();
    let b = Fullfold::open(&b_root).unwrap();
    let dest_truncated = root.path().join("dest-truncated");
    let err = preview(&b, &remote, &dest_truncated).unwrap_err();
    let message = err.to_string();
    assert!(
        message.contains("图片条目") && message.contains("损坏或与记录不一致"),
        "{message}"
    );
    assert!(!dest_truncated.exists());
    drop(b);

    // 篡改：等长但内容/SHA-256 不一致。
    let mut tampered = bytes.clone();
    tampered[0] ^= 0xff;
    fs::write(&original, &tampered).unwrap();
    let b = Fullfold::open(&b_root).unwrap();
    let dest_tampered = root.path().join("dest-tampered");
    let err = preview(&b, &remote, &dest_tampered).unwrap_err();
    let message = err.to_string();
    assert!(
        message.contains("图片条目") && message.contains("损坏或与记录不一致"),
        "{message}"
    );
    assert!(!dest_tampered.exists());
    drop(b);

    // 空文件：明确拒绝。
    fs::write(&original, b"").unwrap();
    let b = Fullfold::open(&b_root).unwrap();
    let dest_empty = root.path().join("dest-empty-original");
    let err = preview(&b, &remote, &dest_empty).unwrap_err();
    let message = err.to_string();
    assert!(
        message.contains("图片条目") && message.contains("主文件为空"),
        "{message}"
    );
    assert!(!dest_empty.exists());
}

#[test]
fn merge_preview_and_apply_accept_valid_image_article_and_video_without_video_original() {
    let root = tempfile::tempdir().unwrap();
    let remote = remote_fixture(root.path());
    let b_root = root.path().join("b");
    let b = Fullfold::open_named(&b_root, Some("乙")).unwrap();
    let image_id = import_image(&b, 7);
    let article_id = create_article(&b, "正常文章条目", "https://example.test/article");
    let video_source = root.path().join("fake-video.mp4");
    fs::write(&video_source, vec![0x5A; 2048]).unwrap();
    let video_id = b
        .import(
            vec![ImportSource::LocalVideo {
                path: video_source,
                filename: "fake-video.mp4".to_string(),
                poster: None,
                duration_ms: 1000,
                width: 64,
                height: 64,
            }],
            &mut |_| {},
        )
        .unwrap()
        .imported_ids[0]
        .clone();
    assert_eq!(b.item(&video_id).unwrap().kind, ItemKind::Video);
    let video_original = b.original_path(&video_id).unwrap();
    assert!(video_original.ends_with("files/original.mp4"));
    let video_dir = video_original.parent().unwrap().parent().unwrap().to_path_buf();
    drop(b);
    // 视频原件按需下载，不参与合并上传；缺失不应被误拒。
    fs::remove_file(video_dir.join("files/original.mp4")).unwrap();

    let b = Fullfold::open(&b_root).unwrap();
    let dest_root = root.path().join("dest-valid");
    let preview = preview(&b, &remote, &dest_root).unwrap();
    assert_eq!(preview.source_active_items, 3, "{preview:?}");
    assert_eq!(preview.cloud_active_items, 1, "{preview:?}");
    assert_eq!(preview.direct_new, 3, "{preview:?}");
    assert_eq!(preview.upload_items, 3, "{preview:?}");
    assert!(preview.upload_bytes > 0, "{preview:?}");

    let cancel = AtomicBool::new(false);
    let result = b
        .cloud_sync_merge_apply(&dest_root, &cancel, &mut |_| {})
        .unwrap();
    assert_eq!(result.imported_items, 3);
    let dest = Fullfold::open(&dest_root).unwrap();
    assert_eq!(dest.item(&image_id).unwrap().kind, ItemKind::Image);
    assert_eq!(dest.item(&article_id).unwrap().kind, ItemKind::Article);
    assert_eq!(dest.item(&video_id).unwrap().kind, ItemKind::Video);
    let imported_original = dest.original_path(&image_id).unwrap();
    assert!(imported_original.is_file());
    assert_eq!(fs::read(imported_original).unwrap(), png_bytes(7));
    assert!(dest.article(&article_id).unwrap().markdown_path.is_file());
}
