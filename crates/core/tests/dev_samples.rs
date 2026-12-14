//! 开发版测试样例种子的真实库级测试（仅开发版构建编译）。

#![cfg(fullfold_dev_edition)]

use fullfold_core::dev_samples;
use fullfold_core::{
    Backend, CaptureImage, CaptureKind, CapturePayload, CaptureSource, Fullfold, ItemKind,
};

fn tiny_png_data_url() -> String {
    let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([220, 30, 40, 255]));
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("编码 PNG");
    let mut out = String::from("data:image/png;base64,");
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    for chunk in png.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        out.push(TABLE[(b[0] >> 2) as usize] as char);
        out.push(TABLE[(((b[0] & 0x03) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[(((b[1] & 0x0f) << 2) | (b[2] >> 6)) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(b[2] & 0x3f) as usize] as char } else { '=' });
    }
    out
}

#[test]
fn seeds_articles_images_video_skipped_and_repeats_cleanly() {
    let dir = tempfile::TempDir::new().expect("临时目录");
    let library = dir.path().join("图库");
    let lib = Fullfold::open(&library).expect("建库");

    let first = dev_samples::seed_if_needed(&lib, None).expect("首次种子");
    assert_eq!(first.status, dev_samples::DevSeedStatus::Seeded);
    // 2 篇文章 + 11 张图片（WebP 动图缺 ffmpeg 跳过）；视频按约定跳过。
    assert_eq!(first.seeded, 13, "skipped={:?}", first.skipped);
    assert_eq!(first.video, dev_samples::DevVideoStatus::SkippedNoFfmpeg);
    assert!(first.skipped.iter().any(|item| item.contains("WebP")));
    assert!(first.skipped.iter().any(|item| item.contains("视频")));

    let counts = lib.counts().expect("计数");
    assert_eq!(counts.all, 13);

    // 清单与标签：所有条目可加载、带 dev-samples 标签。
    let manifest = dev_samples::read_manifest(&library).expect("清单");
    assert_eq!(manifest.version, dev_samples::SAMPLES_VERSION);
    assert_eq!(manifest.items.len(), 13);
    assert_eq!(manifest.video, "skipped-no-ffmpeg");
    for id in &manifest.items {
        let item = lib.item(id).expect("样例条目可读");
        assert!(
            item.tags.iter().any(|tag| tag == dev_samples::SAMPLE_TAG),
            "样例 {} 缺少标签：{:?}",
            id,
            item.tags
        );
    }

    // 文章：公式/代码/表格 + 离线快照（含内联样式、无脚本）。
    let mut checked_article = false;
    for id in &manifest.items {
        let item = lib.item(id).expect("条目");
        if item.kind != ItemKind::Article {
            continue;
        }
        let doc = lib.article(id).expect("正文");
        let markdown = std::fs::read_to_string(&doc.markdown_path).expect("markdown");
        assert!(markdown.contains("$$"), "需要块级公式：{id}");
        assert!(markdown.contains("```"), "需要代码块：{id}");
        assert!(markdown.contains("| --- |"), "需要表格：{id}");
        let html = doc.html_path.expect("应生成离线快照");
        let snapshot = std::fs::read_to_string(html).expect("快照");
        assert!(snapshot.contains("<style>"), "快照必须保留样式");
        assert!(!snapshot.contains("<script"), "快照不得带脚本");
        assert!(
            snapshot.contains("inline/") || snapshot.contains("cover."),
            "快照图片必须已本地化：{id}"
        );
        checked_article = true;
    }
    assert!(checked_article, "至少有一篇文章样例");

    // 二次启动：清单齐全零写入。
    let second = dev_samples::seed_if_needed(&lib, None).expect("二次种子");
    assert_eq!(second.status, dev_samples::DevSeedStatus::UpToDate);
    assert_eq!(lib.counts().expect("计数").all, 13);

    // 手动重置：只删清单内条目。
    let removed = dev_samples::reset(&lib).expect("重置");
    assert_eq!(removed, 13);
    assert_eq!(lib.counts().expect("计数").all, 0);
    assert!(dev_samples::read_manifest(&library).is_none());

    // 重置后可以再次种入。
    let third = dev_samples::seed_if_needed(&lib, None).expect("再种");
    assert_eq!(third.status, dev_samples::DevSeedStatus::Seeded);
    assert_eq!(lib.counts().expect("计数").all, 13);

    // 手动条目在 reset 后必须保留：只清理清单内的样例。
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: "https://example.com/manual-after-samples".to_string(),
            title: "手动条目（保留）".to_string(),
            site: "example".to_string(),
            ..Default::default()
        },
        images: vec![CaptureImage {
            url: "https://example.com/manual.png".to_string(),
            alt: "手动图片".to_string(),
            data_base64: Some(tiny_png_data_url()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let manual = lib.save_capture(&payload, &mut |_| {}).expect("手动入库");
    assert_eq!(manual.accepted, 1);
    let removed = dev_samples::reset(&lib).expect("重置");
    assert_eq!(removed, 13);
    assert_eq!(lib.counts().expect("计数").all, 1, "手动条目不得被清理");
    let manual_id = manual.items.first().expect("手动 id");
    assert!(lib.item(manual_id).is_ok());
}

#[test]
fn non_empty_library_is_never_touched() {
    let dir = tempfile::TempDir::new().expect("临时目录");
    let library = dir.path().join("图库");
    let lib = Fullfold::open(&library).expect("建库");
    // 手工放入一条用户内容。
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: "https://example.com/manual".to_string(),
            title: "手动条目".to_string(),
            site: "example".to_string(),
            ..Default::default()
        },
        images: vec![CaptureImage {
            url: "https://example.com/a.png".to_string(),
            alt: "手动图片".to_string(),
            data_base64: Some(tiny_png_data_url()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let report = lib
        .save_capture(&payload, &mut |_| {})
        .expect("手工入库");
    assert_eq!(report.accepted, 1);

    let outcome = dev_samples::seed_if_needed(&lib, None).expect("种子");
    assert_eq!(outcome.status, dev_samples::DevSeedStatus::SkippedNonEmpty);
    assert_eq!(lib.counts().expect("计数").all, 1, "不得写入用户库");
    assert!(dev_samples::read_manifest(&library).is_none());

    // reset 在无清单时是安全的空操作。
    assert_eq!(dev_samples::reset(&lib).expect("reset"), 0);
    assert_eq!(lib.counts().expect("计数").all, 1);
}
