//! 自选文件夹 / Obsidian 导出配图枚举、重名避让与缺失提示回归测试。

use super::*;
use crate::api::{CaptureArticle, CaptureKind, CapturePayload, CaptureSource};
use fullfold_core::Fullfold;
use std::sync::Arc;

fn seed_multi_image_article(backend: &SharedBackend, title: &str, md: &str) -> (ItemId, PathBuf) {
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: format!("https://example.com/{title}"),
            title: title.to_string(),
            site: "example.com".to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: md.to_string(),
            html: format!("<article><h1>{title}</h1></article>"),
            ..Default::default()
        }),
        ..Default::default()
    };
    let id = backend
        .save_capture(&payload, &mut |_| {})
        .unwrap()
        .items
        .into_iter()
        .next()
        .unwrap();
    let doc = backend.article(&id).unwrap();
    let item_dir = doc.markdown_path.parent().unwrap().parent().unwrap().to_path_buf();
    (id, item_dir)
}

#[test]
fn folder_export_copies_root_files_images_and_rewrites_paths() {
    let dir = tempfile::tempdir().unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(&dir.path().join("lib")).unwrap());
    let md = "# 多图\n\n![](files/img_1.png)\n\n![](files/img_2.png)\n\n<img src=\"files/img_3.png\" />\n";
    let (id, item_dir) = seed_multi_image_article(&backend, "多图文", md);
    for name in ["img_1.png", "img_2.png", "img_3.png"] {
        std::fs::write(item_dir.join("files").join(name), name.as_bytes()).unwrap();
    }
    let out = dir.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    let msg = export_obsidian_items_with(
        &backend, &[id], &out, "", false, false, None, true, None, None, &mut |_, _, _| {}, &mut |_, _| {},
    )
    .unwrap();
    assert!(!msg.contains("缺失图片"), "{msg}");
    let written_md = std::fs::read_to_string(out.join("多图文.md")).unwrap();
    for name in ["img_1.png", "img_2.png", "img_3.png"] {
        assert!(out.join("assets").join(name).is_file(), "missing {name}");
        assert!(written_md.contains(&format!("assets/{name}")), "unrewritten {name}:\n{written_md}");
    }
}

#[test]
fn folder_export_reports_missing_and_avoids_duplicate_collision() {
    let dir = tempfile::tempdir().unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(&dir.path().join("lib")).unwrap());
    let md = "![](files/pic.png)\n\n![](files/inline/pic.png)\n\n![](files/gone.png)\n";
    let (id, item_dir) = seed_multi_image_article(&backend, "冲突与缺失", md);
    std::fs::create_dir_all(item_dir.join("files").join("inline")).unwrap();
    std::fs::write(item_dir.join("files").join("pic.png"), b"root-pic").unwrap();
    std::fs::write(item_dir.join("files").join("inline").join("pic.png"), b"inline-pic").unwrap();
    let out = dir.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    let msg = export_obsidian_items_with(
        &backend, &[id], &out, "", false, false, None, true, None, None, &mut |_, _, _| {}, &mut |_, _| {},
    )
    .unwrap();
    assert!(msg.contains("已写 2 张本地图"), "{msg}");
    assert!(msg.contains("1 张缺失"), "{msg}");
    assert_eq!(std::fs::read(out.join("assets").join("pic.png")).unwrap(), b"inline-pic");
    assert_eq!(std::fs::read(out.join("assets").join("pic-2.png")).unwrap(), b"root-pic");
    let written_md = std::fs::read_to_string(out.join("冲突与缺失.md")).unwrap();
    assert!(written_md.contains("assets/pic.png") && written_md.contains("assets/pic-2.png"), "{written_md}");
}

#[test]
fn folder_export_distinguishes_remote_links_and_keeps_complete_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(&dir.path().join("lib")).unwrap());
    let md = "正文\n\n![](files/ok.png)\n\n![](https://cdn.example.com/miss.jpg)\n";
    let (id, item_dir) = seed_multi_image_article(&backend, "远端未下载", md);
    std::fs::write(item_dir.join("files").join("ok.png"), b"ok-img").unwrap();
    let out = dir.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    let msg = export_obsidian_items_with(
        &backend, &[id], &out, "", false, false, None, true, None, None, &mut |_, _, _| {}, &mut |_, _| {},
    )
    .unwrap();
    assert!(msg.contains("已写 1 张本地图，1 张仅留链接"), "{msg}");
    let written_md = std::fs::read_to_string(out.join("远端未下载.md")).unwrap();
    assert!(written_md.contains("assets/ok.png") && written_md.contains("https://cdn.example.com/miss.jpg"));
}

#[test]
fn folder_export_keeps_failures_and_image_stats_in_one_notice() {
    let dir = tempfile::tempdir().unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(&dir.path().join("lib")).unwrap());
    let md = "正文\n\n![](files/ok.png)\n\n![](files/gone.png)\n";
    let (id, item_dir) = seed_multi_image_article(&backend, "失败也报图", md);
    std::fs::write(item_dir.join("files").join("ok.png"), b"ok-img").unwrap();
    let out = dir.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    let missing_id = "missing-item-id".to_string();
    let msg = export_obsidian_items_with(
        &backend,
        &[id, missing_id],
        &out,
        "",
        false,
        false,
        None,
        true,
        None,
        None,
        &mut |_, _, _| {},
        &mut |_, _| {},
    )
    .unwrap();
    assert!(msg.contains("1 篇失败"), "失败提示被覆盖：{msg}");
    assert!(msg.contains("已写 1 张本地图"), "图片写入统计缺失：{msg}");
    assert!(msg.contains("1 张缺失"), "缺失图片统计缺失：{msg}");
}

#[test]
fn folder_export_quarantines_legacy_unparseable_article_with_recapture_notice() {
    let dir = tempfile::tempdir().unwrap();
    let backend: SharedBackend = Arc::new(Fullfold::open(&dir.path().join("lib")).unwrap());
    let (id, item_dir) = seed_multi_image_article(&backend, "旧剪藏导出隔离", "# 初始\n\n正文");
    let clean = "https://www.xiaohongshu.com/explore/6b2a736d000000000902d745";
    let mut encoded = String::new();
    for byte in format!("{clean}?xsec_token=SECRET_OB_OLD&foo=1").bytes() {
        encoded.push('%');
        for _ in 1..48 {
            encoded.push_str("25");
        }
        encoded.push_str(&format!("{byte:02X}"));
    }
    let old_body = format!("# 旧正文\n\n{encoded}");
    let content_path = item_dir.join("files/content.md");
    std::fs::write(&content_path, old_body.as_bytes()).unwrap();
    let before = std::fs::read(&content_path).unwrap();
    let out = dir.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    let msg = export_obsidian_items_with(
        &backend,
        &[id],
        &out,
        "",
        false,
        false,
        None,
        true,
        None,
        None,
        &mut |_, _, _| {},
        &mut |_, _| {},
    )
    .unwrap();
    assert!(msg.contains("已隔离"), "导出通知需提示隔离: {msg}");
    assert!(msg.contains("重新剪藏"), "导出通知需提示重新剪藏: {msg}");
    let note = std::fs::read_to_string(out.join("旧剪藏导出隔离.md")).unwrap();
    assert!(note.contains("重新剪藏"), "{note}");
    assert!(note.contains("原件仍保留"), "{note}");
    assert!(!note.contains("SECRET_OB_OLD"), "{note}");
    for entry in std::fs::read_dir(&out).unwrap().flatten() {
        if entry.path().is_file() {
            let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
            assert!(!text.contains("SECRET_OB_OLD"), "导出文件泄漏: {}", entry.path().display());
        }
    }
    assert_eq!(std::fs::read(&content_path).unwrap(), before, "旧记录本地字节不得改写");
}
