//! 事项 296：剪藏与收图来源、字段与重复保存修复回归（隔离临时库，不访问真实站点）。

use std::fs;
use std::path::{Path, PathBuf};

use fullfold_core::video::VideoClippingRequest;
use fullfold_core::{
    AttachedVideoPayload, Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload,
    CaptureSource, Exif, Fullfold, ItemKind, Patch,
};

fn tiny_png_data_url(color: [u8; 4]) -> String {
    let img = image::RgbaImage::from_pixel(4, 4, image::Rgba(color));
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .expect("编码 PNG");
    format!("data:image/png;base64,{}", base64(&png))
}

fn base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        out.push(TABLE[(b[0] >> 2) as usize] as char);
        out.push(TABLE[((b[0] & 0b11) << 4 | b[1] >> 4) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((b[1] & 0b1111) << 2 | b[2] >> 6) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(b[2] & 0b111111) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn image_source_payload(
    source_url: &str,
    image_url: &str,
    image_source_url: Option<&str>,
    color: [u8; 4],
) -> CapturePayload {
    CapturePayload {
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: source_url.to_string(),
            title: "测试来源".to_string(),
            site: "example".to_string(),
            ..Default::default()
        },
        images: vec![CaptureImage {
            url: image_url.to_string(),
            alt: "测试图片".to_string(),
            source_url: image_source_url.map(str::to_string),
            data_base64: Some(tiny_png_data_url(color)),
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn article_payload(source_url: &str, marker: &str) -> CapturePayload {
    let markdown = format!("# 测试文章\n\n{marker}\n");
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: source_url.to_string(),
            title: "测试文章".to_string(),
            site: "example.com".to_string(),
            author: Some("作者甲".to_string()),
            published_at: Some("2026-01-02".to_string()),
            excerpt: Some("摘要".to_string()),
            private_url: None,
        },
        article: Some(CaptureArticle {
            markdown: markdown.clone(),
            html: format!("<h1>测试文章</h1><p>{marker}</p>"),
            text: marker.to_string(),
            ..Default::default()
        }),
        ..Default::default()
    }
}


fn item_dir_of(root: &Path, id: &str) -> PathBuf {
    for year in fs::read_dir(root).unwrap().flatten() {
        if !year.file_type().unwrap().is_dir() {
            continue;
        }
        for month in fs::read_dir(year.path()).unwrap().flatten() {
            if !month.file_type().unwrap().is_dir() {
                continue;
            }
            for entry in fs::read_dir(month.path()).unwrap().flatten() {
                if entry.path().join("item.json").is_file() {
                    let json: serde_json::Value =
                        serde_json::from_slice(&fs::read(entry.path().join("item.json")).unwrap())
                            .unwrap();
                    if json["id"].as_str() == Some(id) {
                        return entry.path();
                    }
                }
            }
        }
    }
    panic!("找不到条目目录 {id}");
}

fn set_legacy_source_url_norm(root: &Path, id: &str, dirty_norm: &str) {
    let conn = rusqlite::Connection::open(root.join(".fullfold/index.db")).unwrap();
    let changed = conn
        .execute(
            "UPDATE items SET source_url_norm=?1 WHERE id=?2",
            rusqlite::params![dirty_norm, id],
        )
        .unwrap();
    assert_eq!(changed, 1, "old item row must exist");
}

#[test]
fn image_source_rejects_list_and_home_pages_and_keeps_clean_work_source() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Fullfold::open(dir.path().join("library")).unwrap();

    // Unsplash 列表页兜底：不写入列表页来源，明确给出留空原因。
    let report = lib
        .save_capture(
            &image_source_payload(
                "https://unsplash.com/s/photos/mountain?utm_source=share",
                "https://images.unsplash.com/photo-123",
                None,
                [220, 30, 30, 255],
            ),
            &mut |_| {}
        )
        .unwrap();
    assert_eq!(report.accepted, 1);
    let item = lib.item(&report.items[0]).unwrap();
    assert_eq!(item.source_url, None);
    assert!(
        report.warnings.iter().any(|warning| warning.contains("来源已留空")),
        "warnings={:?}",
        report.warnings
    );

    // 单图来源误写成站点首页：同样拒绝并留空。
    let report = lib
        .save_capture(
            &image_source_payload(
                "https://unsplash.com/photos/real-work",
                "https://images.unsplash.com/photo-456",
                Some("https://unsplash.com/"),
                [30, 220, 30, 255],
            ),
            &mut |_| {}
        )
        .unwrap();
    let item = lib.item(&report.items[0]).unwrap();
    assert_eq!(item.source_url, None);
    assert!(report.warnings.iter().any(|w| w.contains("首页或列表页")));

    // 正常作品原页保留，并剥离追踪参数。
    let report = lib
        .save_capture(
            &image_source_payload(
                "https://unsplash.com/s/photos/mountain",
                "https://images.unsplash.com/photo-789",
                Some("https://unsplash.com/photos/work-1?utm_source=share#top"),
                [30, 30, 220, 255],
            ),
            &mut |_| {}
        )
        .unwrap();
    let item = lib.item(&report.items[0]).unwrap();
    assert_eq!(item.source_url.as_deref(), Some("https://unsplash.com/photos/work-1"));
    assert!(report.warnings.is_empty(), "warnings={:?}", report.warnings);

    // X 列表页兜底拒绝；X status 规范成无 query 的 status 链接。
    let report = lib
        .save_capture(
            &image_source_payload(
                "https://x.com/home",
                "https://pbs.twimg.com/media/A?format=jpg&name=orig",
                None,
                [200, 200, 30, 255],
            ),
            &mut |_| {}
        )
        .unwrap();
    let item = lib.item(&report.items[0]).unwrap();
    assert_eq!(item.source_url, None);

    let report = lib
        .save_capture(
            &image_source_payload(
                "https://x.com/home",
                "https://pbs.twimg.com/media/B?format=jpg&name=orig",
                Some("https://x.com/alice/status/123/photo/1?s=20&t=abc"),
                [30, 200, 200, 255],
            ),
            &mut |_| {}
        )
        .unwrap();
    let item = lib.item(&report.items[0]).unwrap();
    assert_eq!(item.source_url.as_deref(), Some("https://x.com/alice/status/123"));

    // 普通网页图片来源用 canonical 页并去除 utm/分享参数，保留有语义的 query。
    let report = lib
        .save_capture(
            &image_source_payload(
                "https://example.com/post?utm_source=x&utm_medium=y&id=7&fbclid=z#frag",
                "https://example.com/photo.png",
                None,
                [120, 40, 200, 255],
            ),
            &mut |_| {}
        )
        .unwrap();
    let item = lib.item(&report.items[0]).unwrap();
    assert_eq!(item.source_url.as_deref(), Some("https://example.com/post?id=7"));
}

#[test]
fn article_same_page_different_share_links_deduplicates_and_cleans_source() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Fullfold::open(dir.path().join("library")).unwrap();

    let first = lib
        .save_capture(
            &article_payload(
                "https://example.com/post?utm_source=weibo&utm_medium=share",
                "同一篇文章正文",
            ),
            &mut |_| {}
        )
        .unwrap();
    assert_eq!(first.accepted, 1);
    let first_item = lib.item(&first.items[0]).unwrap();
    assert_eq!(first_item.kind, ItemKind::Article);
    assert_eq!(first_item.source_url.as_deref(), Some("https://example.com/post"));

    for variant in [
        "https://example.com/post?utm_source=twitter&utm_campaign=a",
        "https://example.com/post/?fbclid=abc",
        "https://example.com/post#comments",
    ] {
        let duplicate = lib
            .save_capture(&article_payload(variant, "同一篇文章正文"), &mut |_| {})
            .unwrap();
        assert_eq!(duplicate.accepted, 0, "variant={variant}");
        assert_eq!(duplicate.duplicates, 1, "variant={variant}");
        assert_eq!(duplicate.items, vec![first.items[0].clone()]);
    }

    // X 同一推文不同 query/photo 链接同样去重。
    let x_first = lib
        .save_capture(
            &article_payload(
                "https://x.com/alice/status/900?s=20&t=one",
                "同一条推文正文",
            ),
            &mut |_| {}
        )
        .unwrap();
    assert_eq!(x_first.accepted, 1);
    let x_item = lib.item(&x_first.items[0]).unwrap();
    assert_eq!(x_item.source_url.as_deref(), Some("https://x.com/alice/status/900"));
    let x_dup = lib
        .save_capture(
            &article_payload(
                "https://twitter.com/alice/status/900/photo/1?ref_src=twsrc%5Etfw",
                "同一条推文正文",
            ),
            &mut |_| {}
        )
        .unwrap();
    assert_eq!(x_dup.accepted, 0);
    assert_eq!(x_dup.duplicates, 1);
    assert_eq!(x_dup.items, vec![x_first.items[0].clone()]);
}


#[test]
fn image_title_filename_date_excerpt_and_exif_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Fullfold::open(dir.path().join("library")).unwrap();

    // alt 缺失时绝不把「摄影师：X」图注当标题；发布日期/摘要/EXIF 按单图字段落盘。
    let payload = CapturePayload {
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: "https://unsplash.com/photos/canal-night-MR5PWA0d8Ic".to_string(),
            title: "Canal at night".to_string(),
            site: "unsplash.com".to_string(),
            author: Some("Alice".to_string()),
            published_at: None,
            excerpt: Some("Evening canal along the old town".to_string()),
            private_url: None,
        },
        images: vec![CaptureImage {
            url: "https://images.unsplash.com/photo-123?ixid=abc".to_string(),
            alt: String::new(),
            caption: "摄影师：Alice".to_string(),
            source_url: Some("https://unsplash.com/photos/canal-night-MR5PWA0d8Ic".to_string()),
            published_at: Some("2021-07-08".to_string()),
            author: Some("Alice".to_string()),
            exif: Some(Exif {
                camera: Some("Canon EOS R5".to_string()),
                lens: Some("RF 35mm F1.8".to_string()),
                aperture: Some("f/2.8".to_string()),
                iso: Some(100),
                ..Default::default()
            }),
            data_base64: Some(tiny_png_data_url([210, 120, 30, 255])),
            ..Default::default()
        }],
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let id = report.items[0].clone();
    let item = lib.item(&id).unwrap();
    assert_eq!(item.title, "Canal at night", "不能把图注当标题");
    assert_eq!(item.author.as_deref(), Some("Alice"));
    assert_eq!(item.published_at.as_deref(), Some("2021-07-08"));
    assert_eq!(item.excerpt.as_deref(), Some("Evening canal along the old town"));
    assert_eq!(item.original_filename, "photo-123.png", "按实际格式补扩展名");
    let exif = lib.exif(&id).unwrap();
    assert_eq!(exif.camera.as_deref(), Some("Canon EOS R5"));
    assert_eq!(exif.lens.as_deref(), Some("RF 35mm F1.8"));
    assert_eq!(exif.aperture.as_deref(), Some("f/2.8"));
    assert_eq!(exif.iso, Some(100));

    // 纯数字 CDN 文件名（如微信 /640）不能直接展示成 640；用可读名称 + 实际格式。
    let payload = CapturePayload {
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: "https://mp.weixin.qq.com/s/example".to_string(),
            title: "公众号图片".to_string(),
            site: "mp.weixin.qq.com".to_string(),
            ..Default::default()
        },
        images: vec![CaptureImage {
            url: "https://mmbiz.qpic.cn/mmbiz_png/abc/640?wx_fmt=jpeg".to_string(),
            alt: String::new(),
            caption: "作者：小编".to_string(),
            data_base64: Some(tiny_png_data_url([30, 60, 200, 255])),
            ..Default::default()
        }],
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    let item = lib.item(&report.items[0]).unwrap();
    assert!(item.original_filename.starts_with("image-"), "filename={}", item.original_filename);
    assert!(item.original_filename.ends_with(".png"), "filename={}", item.original_filename);
    assert_eq!(item.title, "公众号图片", "有明确页面标题时用页面标题，而不是作者图注");
    assert!(item.title != "作者：小编");

    // alt / 标题都缺失且图注是作者行：标题退到可读文件名主干，而不是图注。
    let payload = CapturePayload {
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: "https://example.com/post".to_string(),
            title: String::new(),
            site: "example.com".to_string(),
            ..Default::default()
        },
        images: vec![CaptureImage {
            url: "https://example.com/files/sunset-view.jpeg".to_string(),
            alt: String::new(),
            caption: "作者：Bob".to_string(),
            data_base64: Some(tiny_png_data_url([20, 180, 90, 255])),
            ..Default::default()
        }],
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    let item = lib.item(&report.items[0]).unwrap();
    assert_eq!(item.title, "sunset-view");
    assert_eq!(item.original_filename, "sunset-view.png", "扩展名以实际解码格式为准");
}


#[test]
fn duplicate_image_merges_selected_meta_and_never_downgrades_existing() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Fullfold::open(dir.path().join("library")).unwrap();
    let f1 = lib.create_folder("旧文件夹", None).unwrap();
    let f2 = lib.create_folder("新文件夹", None).unwrap();
    let bytes = tiny_png_data_url([180, 40, 40, 255]);

    // 首次从列表页捕获：来源按规则留空，并给出明确警告。
    let first = CapturePayload {
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: "https://unsplash.com/".to_string(),
            title: "图集页".to_string(),
            site: "unsplash.com".to_string(),
            ..Default::default()
        },
        tags: vec!["旧标签".to_string()],
        folders: vec![f1.id.clone()],
        note: "第一段备注".to_string(),
        images: vec![CaptureImage {
            url: "https://images.unsplash.com/photo-dup".to_string(),
            alt: "测试图".to_string(),
            data_base64: Some(bytes.clone()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let report = lib.save_capture(&first, &mut |_| {}).unwrap();
    assert_eq!((report.accepted, report.duplicates, report.failed.len()), (1, 0, 0));
    assert!(report.warnings.iter().any(|w| w.contains("列表页")), "warnings={:?}", report.warnings);
    let id = report.items[0].clone();
    let item = lib.item(&id).unwrap();
    assert_eq!(item.source_url, None);

    // 重复保存带来更完整信息 + 新标签/文件夹/备注：全部合并到现有条目。
    let second = CapturePayload {
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: "https://unsplash.com/photos/canal-ABC123".to_string(),
            title: "Canal at night".to_string(),
            site: "unsplash.com".to_string(),
            author: Some("Alice".to_string()),
            published_at: Some("2021-07-08".to_string()),
            excerpt: Some("河畔夜景".to_string()),
            private_url: None,
        },
        tags: vec!["新标签".to_string()],
        folders: vec![f2.id.clone()],
        note: "第二段备注".to_string(),
        images: vec![CaptureImage {
            url: "https://images.unsplash.com/photo-dup".to_string(),
            alt: "另一段图注".to_string(),
            author: Some("Alice".to_string()),
            source_url: Some("https://unsplash.com/photos/canal-ABC123".to_string()),
            published_at: Some("2021-07-08".to_string()),
            exif: Some(Exif {
                camera: Some("Canon EOS R5".to_string()),
                iso: Some(200),
                ..Default::default()
            }),
            data_base64: Some(bytes.clone()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let dup = lib.save_capture(&second, &mut |_| {}).unwrap();
    assert_eq!((dup.accepted, dup.duplicates, dup.failed.len()), (0, 1, 0));
    let item = lib.item(&id).unwrap();
    assert!(item.tags.contains(&"旧标签".to_string()));
    assert!(item.tags.contains(&"新标签".to_string()));
    assert!(item.folders.contains(&f1.id));
    assert!(item.folders.contains(&f2.id));
    assert!(item.note.contains("第一段备注") && item.note.contains("第二段备注"), "note={}", item.note);
    assert_eq!(item.source_url.as_deref(), Some("https://unsplash.com/photos/canal-ABC123"));
    assert_eq!(item.author.as_deref(), Some("Alice"));
    assert_eq!(item.published_at.as_deref(), Some("2021-07-08"));
    assert_eq!(item.excerpt.as_deref(), Some("河畔夜景"));
    let exif = lib.exif(&id).unwrap();
    assert_eq!(exif.camera.as_deref(), Some("Canon EOS R5"));
    assert_eq!(exif.iso, Some(200));

    // 再次重复保存但来源是列表页/更差元数据：只合并标签与备注，绝不覆盖更完整来源/作者/日期/EXIF。
    let third = CapturePayload {
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: "https://unsplash.com/s/photos/canal".to_string(),
            title: "搜索列表".to_string(),
            site: "unsplash.com".to_string(),
            author: Some("板主".to_string()),
            published_at: Some("2020-01-01".to_string()),
            excerpt: Some("更差摘要".to_string()),
            private_url: None,
        },
        tags: vec!["第三标签".to_string()],
        note: "第三段备注".to_string(),
        images: vec![CaptureImage {
            url: "https://images.unsplash.com/photo-dup".to_string(),
            alt: "测试图".to_string(),
            source_url: Some("https://unsplash.com/s/photos/canal".to_string()),
            author: Some("板主".to_string()),
            published_at: Some("2020-01-01".to_string()),
            exif: Some(Exif {
                camera: Some("错误机型".to_string()),
                lens: Some("补充镜头".to_string()),
                ..Default::default()
            }),
            data_base64: Some(bytes),
            ..Default::default()
        }],
        ..Default::default()
    };
    let worse = lib.save_capture(&third, &mut |_| {}).unwrap();
    assert_eq!((worse.accepted, worse.duplicates, worse.failed.len()), (0, 1, 0));
    assert!(worse.warnings.iter().any(|w| w.contains("列表页")), "warnings={:?}", worse.warnings);
    let item = lib.item(&id).unwrap();
    assert!(item.tags.contains(&"第三标签".to_string()));
    assert!(item.note.contains("第三段备注"), "note={}", item.note);
    assert_eq!(item.source_url.as_deref(), Some("https://unsplash.com/photos/canal-ABC123"));
    assert_eq!(item.author.as_deref(), Some("Alice"));
    assert_eq!(item.published_at.as_deref(), Some("2021-07-08"));
    assert_eq!(item.excerpt.as_deref(), Some("河畔夜景"));
    let exif = lib.exif(&id).unwrap();
    assert_eq!(exif.camera.as_deref(), Some("Canon EOS R5"));
    assert_eq!(exif.lens.as_deref(), Some("补充镜头"), "空 EXIF 字段可补齐");
}

#[test]
fn duplicate_and_new_image_counts_stay_accurate() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Fullfold::open(dir.path().join("library")).unwrap();
    let first = image_source_payload(
        "https://example.com/post",
        "https://example.com/a.png",
        None,
        [10, 20, 30, 255],
    );
    let report = lib.save_capture(&first, &mut |_| {}).unwrap();
    assert_eq!((report.accepted, report.duplicates), (1, 0));

    let mut mixed = image_source_payload(
        "https://example.com/post",
        "https://example.com/a.png",
        None,
        [10, 20, 30, 255],
    );
    mixed.images.push(CaptureImage {
        url: "https://example.com/b.png".to_string(),
        alt: "第二张".to_string(),
        data_base64: Some(tiny_png_data_url([200, 100, 50, 255])),
        ..Default::default()
    });
    let report = lib.save_capture(&mixed, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    assert_eq!(report.duplicates, 1);
    assert_eq!(report.items.len(), 1, "items 只列本次新增条目，重复计数单独准确上报");
    assert!(report.failed.is_empty());
}

#[test]
fn export_markdown_has_publish_date_and_manifest_keeps_author_and_exif() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Fullfold::open(dir.path().join("library")).unwrap();
    let payload = CapturePayload {
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: "https://unsplash.com/photos/export-ABC".to_string(),
            title: "Export photo".to_string(),
            site: "unsplash.com".to_string(),
            author: Some("Alice".to_string()),
            published_at: Some("2021-07-08".to_string()),
            excerpt: Some("导出摘要".to_string()),
            private_url: None,
        },
        images: vec![CaptureImage {
            url: "https://images.unsplash.com/photo-export".to_string(),
            alt: "Export photo".to_string(),
            source_url: Some("https://unsplash.com/photos/export-ABC".to_string()),
            published_at: Some("2021-07-08".to_string()),
            exif: Some(Exif {
                camera: Some("Canon EOS R5".to_string()),
                lens: Some("RF 35mm F1.8".to_string()),
                iso: Some(100),
                ..Default::default()
            }),
            data_base64: Some(tiny_png_data_url([90, 140, 220, 255])),
            ..Default::default()
        }],
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    let manifest: serde_json::Value = serde_json::from_slice(
        &std::fs::read(exported.output_dir.join("manifest.json")).unwrap(),
    )
    .unwrap();
    let entry = manifest["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["title"] == "Export photo")
        .unwrap();
    assert_eq!(entry["author"], "Alice");
    assert_eq!(entry["published_at"], "2021-07-08");
    assert_eq!(entry["exif"]["camera"], "Canon EOS R5");
    let md_rel = entry["markdown_path"].as_str().unwrap();
    let markdown = std::fs::read_to_string(exported.output_dir.join(md_rel)).unwrap();
    assert!(markdown.contains("- 发布时间：2021-07-08"), "markdown={markdown}");
    assert!(markdown.contains("- 作者：Alice"), "markdown={markdown}");
    assert!(markdown.contains("- 来源：<https://unsplash.com/photos/export-ABC>"), "markdown={markdown}");
}


#[test]
fn legacy_dirty_source_url_norms_still_dedupe_articles_and_videos_without_rewriting_old_records() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();

    // Legacy article rows can carry pre-fix dirty source_url_norm values (utm/share or X variants).
    let first = lib
        .save_capture(
            &article_payload("https://example.com/legacy-post", "旧文章正文稳定"),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(first.accepted, 1);
    let article_id = first.items[0].clone();
    let article_dir = item_dir_of(&root, &article_id);

    for dirty in [
        "https://example.com/legacy-post/?utm_source=weibo&utm_medium=share",
        "https://example.com/legacy-post?fbclid=legacy#old",
        "https://example.com/legacy-post?share_from=old&spm=abc",
    ] {
        set_legacy_source_url_norm(&root, &article_id, dirty);
        let before = fs::read(article_dir.join("item.json")).unwrap();
        let dup = lib
            .save_capture(
                &article_payload(
                    "https://example.com/legacy-post?utm_source=new&utm_campaign=x",
                    "旧文章正文稳定",
                ),
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(dup.accepted, 0, "dirty legacy norm {dirty} must hit old article");
        assert_eq!(dup.duplicates, 1, "dirty legacy norm {dirty}");
        assert_eq!(dup.items, vec![article_id.clone()]);
        assert_eq!(
            fs::read(article_dir.join("item.json")).unwrap(),
            before,
            "old item.json bytes must stay unchanged for {dirty}"
        );
    }

    // X legacy foreign-host / photo / query variants also match the canonical new URL.
    let x_first = lib
        .save_capture(
            &article_payload("https://x.com/alice/status/770", "旧推文正文稳定"),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(x_first.accepted, 1);
    let x_id = x_first.items[0].clone();
    let x_dir = item_dir_of(&root, &x_id);
    for dirty in [
        "https://twitter.com/alice/status/770?s=20&t=legacy",
        "https://x.com/alice/status/770/photo/1?ref_src=twsrc%5Etfw",
        "https://x.com/i/web/status/770?utm_source=share",
    ] {
        set_legacy_source_url_norm(&root, &x_id, dirty);
        let before = fs::read(x_dir.join("item.json")).unwrap();
        let dup = lib
            .save_capture(
                &article_payload("https://x.com/alice/status/770?s=20&t=new", "旧推文正文稳定"),
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(dup.accepted, 0, "X dirty legacy norm {dirty} must hit old article");
        assert_eq!(dup.duplicates, 1, "X dirty legacy norm {dirty}");
        assert_eq!(
            fs::read(x_dir.join("item.json")).unwrap(),
            before,
            "old X item bytes must stay unchanged"
        );
    }

    // Same legacy source URL but changed body content must not be swallowed by URL alone (SHA dedupe).
    set_legacy_source_url_norm(&root, &article_id, "https://example.com/legacy-post?utm_source=old");
    let changed = lib
        .save_capture(
            &article_payload("https://example.com/legacy-post", "新的正文内容不同"),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(changed.accepted, 1);
    assert_eq!(changed.duplicates, 0);

    // Video duplicate matching also accepts legacy dirty norms and leaves old bytes untouched.
    let video_request = |page_url: &str| VideoClippingRequest {
        page_url: page_url.to_string(),
        media_url: None,
        title: "测试视频".to_string(),
        poster: None,
        platform: None,
        captured_at: None,
        duration_ms: Some(12_500),
        expected_bytes: Some(1_000_000),
        tags: Vec::new(),
        folders: Vec::new(),
        private_url: None,
    };
    let saved = lib
        .save_video_clipping(&video_request("https://x.com/alice/status/880"))
        .unwrap();
    assert!(!saved.duplicate);
    let video_dir = item_dir_of(&root, &saved.id);
    for dirty in [
        "https://twitter.com/alice/status/880?s=20&t=legacy",
        "https://x.com/alice/status/880/photo/1?ref_src=twsrc%5Etfw&utm_source=share",
    ] {
        set_legacy_source_url_norm(&root, &saved.id, dirty);
        let before = fs::read(video_dir.join("item.json")).unwrap();
        let dup = lib
            .save_video_clipping(&video_request("https://x.com/alice/status/880"))
            .unwrap();
        assert!(dup.duplicate, "dirty legacy video norm {dirty} must hit old video");
        assert_eq!(dup.id, saved.id);
        assert_eq!(
            fs::read(video_dir.join("item.json")).unwrap(),
            before,
            "old video bytes must stay unchanged for {dirty}"
        );
    }
}

#[test]
fn duplicate_trashed_image_reports_not_applied_and_keeps_old_meta() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Fullfold::open(dir.path().join("library")).unwrap();
    let f1 = lib.create_folder("旧文件夹", None).unwrap();
    let f2 = lib.create_folder("新文件夹", None).unwrap();
    let bytes = tiny_png_data_url([44, 155, 200, 255]);
    let first = CapturePayload {
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: "https://unsplash.com/photos/trash-dup-ABC".to_string(),
            title: "旧标题".to_string(),
            site: "unsplash.com".to_string(),
            ..Default::default()
        },
        tags: vec!["旧标签".to_string()],
        folders: vec![f1.id.clone()],
        note: "旧备注".to_string(),
        images: vec![CaptureImage {
            url: "https://images.unsplash.com/photo-trash-dup".to_string(),
            alt: "测试图".to_string(),
            data_base64: Some(bytes.clone()),
            ..Default::default()
        }],
        ..Default::default()
    };
    let report = lib.save_capture(&first, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    lib.trash(std::slice::from_ref(&id)).unwrap();

    let second = CapturePayload {
        kind: CaptureKind::Images,
        source: first.source.clone(),
        tags: vec!["新标签".to_string()],
        folders: vec![f2.id.clone()],
        note: "新备注".to_string(),
        images: vec![CaptureImage {
            url: "https://images.unsplash.com/photo-trash-dup".to_string(),
            alt: "测试图".to_string(),
            data_base64: Some(bytes),
            ..Default::default()
        }],
        ..Default::default()
    };
    let dup = lib.save_capture(&second, &mut |_| {}).unwrap();
    assert_eq!(dup.accepted, 0);
    assert_eq!(dup.duplicates, 1);
    assert_eq!(dup.duplicate_skipped, 1, "trashed duplicate must report skipped meta");
    assert!(dup.items.is_empty());
    assert!(
        dup.warnings.iter().any(|w| w.contains("回收站") && w.contains("未应用")),
        "warnings={:?}",
        dup.warnings
    );
    let item = lib.item(&id).unwrap();
    assert!(item.tags.contains(&"旧标签".to_string()));
    assert!(!item.tags.contains(&"新标签".to_string()), "trashed old tags must stay unchanged");
    assert_eq!(item.folders, vec![f1.id.clone()], "trashed folders must stay unchanged");
    assert_eq!(item.note, "旧备注", "trashed note must stay unchanged");
    assert!(item.deleted_at.is_some(), "must remain in trash");
}

#[test]
fn duplicate_article_appends_note_and_warns_for_invalid_folders() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Fullfold::open(dir.path().join("library")).unwrap();
    let f1 = lib.create_folder("旧文件夹", None).unwrap();
    let f2 = lib.create_folder("新文件夹", None).unwrap();
    let first = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/note-merge".to_string(),
            title: "备注合并文章".to_string(),
            site: "example.com".to_string(),
            ..Default::default()
        },
        folders: vec![f1.id.clone()],
        note: "第一段文章备注".to_string(),
        article: Some(CaptureArticle {
            markdown: "# 备注合并文章\n\n正文稳定\n".to_string(),
            html: "<h1>备注合并文章</h1><p>正文稳定</p>".to_string(),
            text: "正文稳定".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&first, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let id = report.items[0].clone();

    let second = CapturePayload {
        kind: CaptureKind::Article,
        source: first.source.clone(),
        tags: vec!["新标签".to_string()],
        folders: vec![f2.id.clone(), "fld_missing".to_string()],
        note: "第二段文章备注".to_string(),
        article: first.article.clone(),
        ..Default::default()
    };
    let dup = lib.save_capture(&second, &mut |_| {}).unwrap();
    assert_eq!(dup.accepted, 0);
    assert_eq!(dup.duplicates, 1);
    assert!(dup.items.iter().any(|item| item == &id));
    assert!(
        dup.warnings.iter().any(|w| w.contains("文件夹") && w.contains("未应用")),
        "warnings={:?}",
        dup.warnings
    );
    let item = lib.item(&id).unwrap();
    assert!(item.note.contains("第一段文章备注") && item.note.contains("第二段文章备注"), "note={}", item.note);
    assert!(item.tags.contains(&"新标签".to_string()));
    assert!(item.folders.contains(&f1.id));
    assert!(item.folders.contains(&f2.id));
    assert!(!item.folders.contains(&"fld_missing".to_string()));
}

#[test]
fn x_listing_article_capture_leaves_source_empty_with_warning_and_keeps_by_title() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Fullfold::open(dir.path().join("library")).unwrap();
    let report = lib
        .save_capture(
            &article_payload("https://x.com/home", "列表弹层中的长文正文"),
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(report.accepted, 1);
    assert!(
        report.warnings.iter().any(|w| w.contains("首页或列表页") && w.contains("来源已留空")),
        "warnings={:?}",
        report.warnings
    );
    let item = lib.item(&report.items[0]).unwrap();
    assert_eq!(item.source_url, None);

    // "By the Sea" is a title, not a byline; it must not be rejected as caption/author line.
    let payload = CapturePayload {
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: "https://example.com/sea".to_string(),
            title: String::new(),
            site: "example.com".to_string(),
            ..Default::default()
        },
        images: vec![CaptureImage {
            url: "https://example.com/files/sea.jpeg".to_string(),
            alt: String::new(),
            caption: "By the Sea".to_string(),
            data_base64: Some(tiny_png_data_url([11, 99, 177, 255])),
            ..Default::default()
        }],
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    let item = lib.item(&report.items[0]).unwrap();
    assert_eq!(item.title, "By the Sea", "title must not be misclassified as byline");
}


fn xhs_private_payload(note_id: &str, token: &str, markdown_marker: &str) -> CapturePayload {
    let clean = format!("https://www.xiaohongshu.com/explore/{note_id}");
    let raw_private = format!(
        "{clean}?xsec_token={token}&xsec_source=pc_search&share_from_user_hidden=true&utm_source=wechat<nav>"
    );
    let markdown = format!("# 小红书笔记\n\n{markdown_marker}\n\n[查看原笔记]({clean})\n");
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: clean.clone(),
            title: "小红书笔记".to_string(),
            site: "xiaohongshu.com".to_string(),
            author: Some("作者甲".to_string()),
            published_at: Some("2026-01-02".to_string()),
            excerpt: Some("摘要".to_string()),
            private_url: Some(raw_private.replace("<nav>", "")),
        },
        article: Some(CaptureArticle {
            markdown,
            html: format!(
                "<h1>小红书笔记</h1><p>{markdown_marker}</p>\
                 <a href=\"{clean}?xsec_token={token}&xsec_source=pc_feed&utm_source=wechat\">原文</a>"
            ),
            text: markdown_marker.to_string(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn assert_no_token_in_tree(root: &Path, token: &str) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            for entry in fs::read_dir(&path).unwrap().flatten() {
                stack.push(entry.path());
            }
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        assert!(
            !text.contains(token),
            "token leaked in {} ({})",
            path.display(),
            text.chars().take(200).collect::<String>()
        );
    }
}

#[test]
fn xhs_private_open_url_is_minimal_local_only_and_public_outputs_stay_sanitized() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let note_id = "6b2a736d000000000902d745";
    let token = "SECRET_TOKEN_abc123";
    let payload = xhs_private_payload(note_id, token, "正文稳定内容");
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let id = report.items[0].clone();
    let clean = format!("https://www.xiaohongshu.com/explore/{note_id}");
    let expected_private = format!("{clean}?xsec_token={token}");

    let item = lib.item(&id).unwrap();
    assert_eq!(item.source_url.as_deref(), Some(clean.as_str()));
    assert_eq!(item.source_open_url.as_deref(), Some(expected_private.as_str()));
    assert_eq!(item.open_source_url(), Some(expected_private.as_str()));
    let item_dir = item_dir_of(&root, &id);
    let item_json: serde_json::Value =
        serde_json::from_slice(&fs::read(item_dir.join("item.json")).unwrap()).unwrap();
    assert_eq!(item_json["source_url"], clean);
    assert_eq!(item_json["source_open_url"], expected_private);
    assert!(!expected_private.contains("xsec_source"));
    assert!(!expected_private.contains("utm_source"));
    assert!(!expected_private.contains("share_from_user_hidden"));

    // Local snapshot/content remain sanitized even when raw HTML had a tokenized share link.
    let snapshot = fs::read_to_string(item_dir.join("files/snapshot.html")).unwrap();
    assert!(!snapshot.contains(token), "snapshot leaked token");
    assert!(!snapshot.contains("xsec_token"), "snapshot leaked token param");
    assert!(snapshot.contains(&clean), "snapshot should keep clean public link");
    let markdown = fs::read_to_string(item_dir.join("files/content.md")).unwrap();
    assert!(!markdown.contains(token), "content leaked token");

    // Index/search columns must never contain the token; public list/detail source stays clean.
    let conn = rusqlite::Connection::open(root.join(".fullfold/index.db")).unwrap();
    let row: (Option<String>, String, String) = conn
        .query_row(
            "SELECT source_url, source_url_norm, IFNULL(search,'') FROM items WHERE id=?1",
            rusqlite::params![&id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(row.0.as_deref(), Some(clean.as_str()));
    assert!(!row.1.contains(token) && !row.2.contains(token));
    assert!(row.1.contains(note_id));
    let conn_hits: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM items WHERE IFNULL(source_url,'') LIKE ?1 OR IFNULL(search,'') LIKE ?1",
            rusqlite::params![format!("%{token}%")],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(conn_hits, 0, "public indexed columns must not expose the private token");

    // Library export (Markdown/manifest) also never contains the token.
    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    assert_no_token_in_tree(&exported.output_dir, token);

    // Same note with a different token dedupes on canonical source; old private token untouched.
    let before_item_json = fs::read(item_dir.join("item.json")).unwrap();
    let duplicate = xhs_private_payload(note_id, "SECOND_TOKEN_xyz789", "正文稳定内容");
    let dup = lib.save_capture(&duplicate, &mut |_| {}).unwrap();
    assert_eq!(dup.accepted, 0);
    assert_eq!(dup.duplicates, 1);
    assert_eq!(dup.items, vec![id.clone()]);
    let item = lib.item(&id).unwrap();
    assert_eq!(item.source_url.as_deref(), Some(clean.as_str()));
    assert_eq!(item.source_open_url.as_deref(), Some(expected_private.as_str()));
    assert_eq!(fs::read(item_dir.join("item.json")).unwrap(), before_item_json);
}

#[test]
fn xhs_private_url_is_ignored_for_old_records_and_other_sources() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Fullfold::open(dir.path().join("library")).unwrap();
    let note_id = "6b2a736d000000000902d745";
    let clean = format!("https://www.xiaohongshu.com/explore/{note_id}");

    // Old record without private field: duplicate must not backfill source_open_url.
    let old_style = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: clean.clone(),
            title: "旧记录".to_string(),
            site: "xiaohongshu.com".to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: "# 旧记录\n\n旧正文\n".to_string(),
            html: "<h1>旧记录</h1><p>旧正文</p>".to_string(),
            text: "旧正文".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&old_style, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    let item_dir = item_dir_of(dir.path().join("library").as_path(), &id);
    let before = fs::read(item_dir.join("item.json")).unwrap();
    let dup_no_meta = CapturePayload {
        source: CaptureSource {
            private_url: Some(format!("{clean}?xsec_token=OLD_BACKFILL_TOKEN")),
            ..old_style.source.clone()
        },
        ..old_style.clone()
    };
    let dup = lib.save_capture(&dup_no_meta, &mut |_| {}).unwrap();
    assert_eq!(dup.duplicates, 1);
    assert_eq!(
        fs::read(item_dir.join("item.json")).unwrap(),
        before,
        "old record bytes must not be rewritten when only private URL differs"
    );
    let item = lib.item(&id).unwrap();
    assert_eq!(item.source_open_url, None);
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(item_dir.join("item.json")).unwrap()).unwrap();
    assert!(json.get("source_open_url").is_none());

    // Old duplicate with new metadata still must not gain source_open_url.
    let dup_meta = CapturePayload {
        source: old_style.source.clone(),
        tags: vec!["新标签".into()],
        ..old_style.clone()
    };
    let dup = lib.save_capture(&dup_meta, &mut |_| {}).unwrap();
    assert_eq!(dup.duplicates, 1);
    let item = lib.item(&id).unwrap();
    assert_eq!(item.source_open_url, None);
    assert!(item.tags.contains(&"新标签".to_string()));

    // Private XHS URL on a non-XHS source is ignored.
    let mut other = article_payload("https://example.com/post", "普通网页正文");
    other.source.private_url = Some(format!("{clean}?xsec_token=WRONG_HOST_TOKEN"));
    let report = lib.save_capture(&other, &mut |_| {}).unwrap();
    let other_item = lib.item(&report.items[0]).unwrap();
    assert_eq!(other_item.source_open_url, None);

    // New XHS image capture with private token keeps it only in private open field.
    let image_payload = CapturePayload {
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: clean.clone(),
            title: "图片笔记".to_string(),
            site: "xiaohongshu.com".to_string(),
            private_url: Some(format!(
                "{clean}?xsec_token=IMAGE_TOKEN_123&utm_source=x"
            )),
            ..Default::default()
        },
        images: vec![CaptureImage {
            url: "https://sns-webpic-qc.xhscdn.com/a.jpg".to_string(),
            alt: "图片".to_string(),
            data_base64: Some(tiny_png_data_url([33, 99, 166, 255])),
            ..Default::default()
        }],
        ..Default::default()
    };
    let report = lib.save_capture(&image_payload, &mut |_| {}).unwrap();
    let image_item = lib.item(&report.items[0]).unwrap();
    assert_eq!(image_item.source_url.as_deref(), Some(clean.as_str()));
    assert_eq!(
        image_item.source_open_url.as_deref(),
        Some(format!("{clean}?xsec_token=IMAGE_TOKEN_123").as_str())
    );

    // New XHS video record keeps minimal private URL; token variant dedupes.
    let video = lib
        .save_video_clipping(&VideoClippingRequest {
            page_url: clean.clone(),
            media_url: None,
            title: "视频笔记".to_string(),
            poster: None,
            platform: Some("xiaohongshu".to_string()),
            captured_at: None,
            duration_ms: Some(1000),
            expected_bytes: None,
            tags: Vec::new(),
            folders: Vec::new(),
            private_url: Some(format!(
                "{clean}?xsec_token=VIDEO_TOKEN_123&xsec_source=pc_feed&utm_source=x"
            )),
        })
        .unwrap();
    let video_item = lib.item(&video.id).unwrap();
    assert_eq!(video_item.source_url.as_deref(), Some(clean.as_str()));
    assert_eq!(
        video_item.source_open_url.as_deref(),
        Some(format!("{clean}?xsec_token=VIDEO_TOKEN_123").as_str())
    );
    let video_dup = lib
        .save_video_clipping(&VideoClippingRequest {
            page_url: clean.clone(),
            media_url: None,
            title: "视频笔记".to_string(),
            poster: None,
            platform: Some("xiaohongshu".to_string()),
            captured_at: None,
            duration_ms: Some(1000),
            expected_bytes: None,
            tags: Vec::new(),
            folders: Vec::new(),
            private_url: Some(format!("{clean}?xsec_token=VIDEO_TOKEN_OTHER")),
        })
        .unwrap();
    assert!(video_dup.duplicate);
    let video_item = lib.item(&video.id).unwrap();
    assert_eq!(
        video_item.source_open_url.as_deref(),
        Some(format!("{clean}?xsec_token=VIDEO_TOKEN_123").as_str())
    );
}

fn assert_no_secret_in_tree(root: &Path, secrets: &[&str]) {
    let mut stack = vec![root.to_path_buf()];
    while let Some(path) = stack.pop() {
        if path.is_dir() {
            for entry in fs::read_dir(&path).unwrap().flatten() {
                stack.push(entry.path());
            }
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        for secret in secrets {
            assert!(
                !text.contains(secret),
                "secret `{secret}` leaked in {} ({})",
                path.display(),
                text.chars().take(240).collect::<String>()
            );
        }
    }
}

fn assert_text_clean(text: &str, secrets: &[&str]) {
    for secret in secrets {
        assert!(
            !text.contains(secret),
            "secret `{secret}` leaked: {}",
            text.chars().take(300).collect::<String>()
        );
    }
}

#[test]
fn article_public_markdown_snapshot_css_entities_and_export_never_leak_private_token() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let note_id = "6b2a736d000000000902d745";
    let token = "SECRET_TOKEN_P3_LEAK";
    let clean = format!("https://www.xiaohongshu.com/explore/{note_id}");
    let raw_private = format!(
        "{clean}?xsec_token={token}&xsec_source=pc_search&utm_source=wechat"
    );
    let markdown = format!(
        "# 小红书全文\n\n[查看原笔记]({clean}?xsec_token={token}&xsec_source=pc_search&utm_source=wechat)\n\n         <{clean}?foo=1&amp;xsec_token={token}>\n\n         [个人页](https://www.xiaohongshu.com/user/profile/u1?tab=notes&xsec_token={token})\n\n         [普通网页](https://example.com/post?utm_source=keep)\n\n         ![配图]({clean}?xsec_token={token})\n"
    );
    let html = format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><title>小红书全文</title><style>
.hero {{ background-image: url("{clean}?xsec_token={token}&xsec_source=pc_feed&utm_source=wechat"); }}
</style></head><body>
<div class="hero" style="background-image:url('{clean}?xsec_token={token}&utm_source=wechat')">正文</div>
<a href="{clean}?foo=1&amp;xsec_token={token}&amp;utm_source=x">实体链接</a>
<p>可见链接 {clean}?xsec_token={token}&xsec_source=pc_feed</p>
<img src="{clean}?xsec_token={token}" alt="图">
</body></html>"#
    );
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: clean.clone(),
            title: "小红书全文".to_string(),
            site: "xiaohongshu.com".to_string(),
            author: Some("作者甲".to_string()),
            published_at: Some("2026-01-02".to_string()),
            excerpt: Some("摘要".to_string()),
            private_url: Some(raw_private),
        },
        article: Some(CaptureArticle {
            markdown: markdown.clone(),
            html,
            text: "正文".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let id = report.items[0].clone();
    let item_dir = item_dir_of(&root, &id);
    let secrets = [token, "xsec_token", "xsec_source"];

    let item = lib.item(&id).unwrap();
    assert_eq!(item.source_url.as_deref(), Some(clean.as_str()));
    assert_eq!(
        item.source_open_url.as_deref(),
        Some(format!("{clean}?xsec_token={token}").as_str())
    );
    let local_json = fs::read_to_string(item_dir.join("item.json")).unwrap();
    assert!(local_json.contains(token), "private field itself may keep minimal token");

    let markdown_out = fs::read_to_string(item_dir.join("files/content.md")).unwrap();
    assert_text_clean(&markdown_out, &secrets);
    assert!(markdown_out.contains(&clean), "clean note link kept: {markdown_out}");
    assert!(
        markdown_out.contains("https://example.com/post?utm_source=keep"),
        "non-XHS public link untouched: {markdown_out}"
    );
    let snapshot = fs::read_to_string(item_dir.join("files/snapshot.html")).unwrap();
    assert_text_clean(&snapshot, &secrets);
    assert!(snapshot.contains(&clean), "snapshot keeps clean public note URL");

    let conn = rusqlite::Connection::open(root.join(".fullfold/index.db")).unwrap();
    let row: (Option<String>, String, String) = conn
        .query_row(
            "SELECT source_url, source_url_norm, IFNULL(search,'') FROM items WHERE id=?1",
            rusqlite::params![&id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(row.0.as_deref(), Some(clean.as_str()));
    assert_text_clean(&row.1, &secrets);
    assert_text_clean(&row.2, &secrets);
    drop(conn);

    let quiet_md = lib.export_quiet_markdown(&id, false).unwrap().markdown;
    assert_text_clean(&quiet_md, &secrets);
    let quiet_xml = lib.export_quiet_docxml(&id, false).unwrap().xml;
    assert_text_clean(&quiet_xml, &secrets);
    let exported_markdown = lib
        .article_markdown_for_export(&id, false, "zh-CN")
        .unwrap()
        .unwrap();
    assert_text_clean(&exported_markdown, &secrets);

    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    assert_no_secret_in_tree(&exported.output_dir, &secrets);

    // Fragment HTML (article::sanitize_html path) with encoded inline style and entity href.
    let frag_token = "SECRET_TOKEN_FRAG";
    let frag_payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/fragment".to_string(),
            title: "片段文章".to_string(),
            site: "example.com".to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: format!(
                "# 片段文章\n\n[链接]({clean}?xsec_token={frag_token})\n"
            ),
            html: format!(
                r#"<div style="background-image:url(&quot;{clean}?xsec_token={frag_token}&amp;utm_source=x&quot;)">正文</div>
<a href="{clean}?foo=1&amp;xsec_token={frag_token}">链接</a>"#
            ),
            text: "正文".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let frag_report = lib.save_capture(&frag_payload, &mut |_| {}).unwrap();
    assert_eq!(frag_report.accepted, 1);
    let frag_dir = item_dir_of(&root, &frag_report.items[0]);
    let frag_md = fs::read_to_string(frag_dir.join("files/content.md")).unwrap();
    assert_text_clean(&frag_md, &[frag_token, "xsec_token"]);
    let frag_snapshot = fs::read_to_string(frag_dir.join("files/snapshot.html")).unwrap();
    assert_text_clean(&frag_snapshot, &[frag_token, "xsec_token"]);
}

#[test]
fn video_raw_page_url_with_token_is_sanitized_in_public_fields_index_fts_and_export() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let note_id = "6b2a736d000000000902d745";
    let token = "SECRET_TOKEN_VIDEO_RAW";
    let clean = format!("https://www.xiaohongshu.com/explore/{note_id}");
    let raw_page = format!(
        "{clean}?xsec_token={token}&xsec_source=pc_feed&utm_source=wechat"
    );
    let outcome = lib
        .save_video_clipping(&VideoClippingRequest {
            page_url: raw_page.clone(),
            media_url: None,
            title: "小红书视频".to_string(),
            poster: None,
            platform: Some("xiaohongshu".to_string()),
            captured_at: None,
            duration_ms: Some(1000),
            expected_bytes: None,
            tags: Vec::new(),
            folders: Vec::new(),
            private_url: Some(raw_page.clone()),
        })
        .unwrap();
    let id = outcome.id.clone();
    let item_dir = item_dir_of(&root, &id);
    let secrets = [token, "xsec_token", "xsec_source"];

    let item = lib.item(&id).unwrap();
    assert_eq!(item.source_url.as_deref(), Some(clean.as_str()));
    assert_eq!(
        item.source_open_url.as_deref(),
        Some(format!("{clean}?xsec_token={token}").as_str())
    );
    assert_eq!(item.videos[0].page_url, clean);
    let item_json_text = fs::read_to_string(item_dir.join("item.json")).unwrap();
    let mut item_json_value: serde_json::Value = serde_json::from_str(&item_json_text).unwrap();
    assert_eq!(
        item_json_value["source_open_url"],
        format!("{clean}?xsec_token={token}")
    );
    item_json_value.as_object_mut().unwrap().remove("source_open_url");
    assert_text_clean(&item_json_value.to_string(), &secrets);

    let conn = rusqlite::Connection::open(root.join(".fullfold/index.db")).unwrap();
    let row: (Option<String>, String, String) = conn
        .query_row(
            "SELECT source_url, source_url_norm, IFNULL(search,'') FROM items WHERE id=?1",
            rusqlite::params![&id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(row.0.as_deref(), Some(clean.as_str()));
    assert_text_clean(&row.1, &secrets);
    assert_text_clean(&row.2, &secrets);
    drop(conn);

    let before = fs::read(item_dir.join("item.json")).unwrap();
    let dup = lib
        .save_video_clipping(&VideoClippingRequest {
            page_url: format!("{clean}?xsec_token=SECOND_VIDEO_TOKEN_OTHER&xsec_source=pc_feed"),
            media_url: None,
            title: "小红书视频".to_string(),
            poster: None,
            platform: Some("xiaohongshu".to_string()),
            captured_at: None,
            duration_ms: Some(1000),
            expected_bytes: None,
            tags: Vec::new(),
            folders: Vec::new(),
            private_url: Some(format!("{clean}?xsec_token=SECOND_VIDEO_TOKEN_OTHER")),
        })
        .unwrap();
    assert!(dup.duplicate);
    assert_eq!(dup.id, id);
    assert_eq!(fs::read(item_dir.join("item.json")).unwrap(), before);
    let item = lib.item(&id).unwrap();
    assert_eq!(
        item.source_open_url.as_deref(),
        Some(format!("{clean}?xsec_token={token}").as_str())
    );
    assert!(!item.source_url.as_deref().unwrap_or("").contains("SECOND_VIDEO_TOKEN_OTHER"));

    // Raw page URL alone (without private_url) still keeps only minimal private token.
    let note2 = "aaaaaaaaaaaaaaaaaaaaaaaa";
    let clean2 = format!("https://www.xiaohongshu.com/explore/{note2}");
    let outcome2 = lib
        .save_video_clipping(&VideoClippingRequest {
            page_url: format!("{clean2}?xsec_token=RAW_ONLY_TOKEN&xsec_source=pc_feed"),
            media_url: None,
            title: "无私有入参视频".to_string(),
            poster: None,
            platform: Some("xiaohongshu".to_string()),
            captured_at: None,
            duration_ms: Some(1000),
            expected_bytes: None,
            tags: Vec::new(),
            folders: Vec::new(),
            private_url: None,
        })
        .unwrap();
    let item2 = lib.item(&outcome2.id).unwrap();
    assert_eq!(item2.source_url.as_deref(), Some(clean2.as_str()));
    assert_eq!(
        item2.source_open_url.as_deref(),
        Some(format!("{clean2}?xsec_token=RAW_ONLY_TOKEN").as_str())
    );
    assert_eq!(item2.videos[0].page_url, clean2);

    // Article attached video fallback and explicit video.page_url both cleaned in item.json + video.json.
    let article_note = "bbbbbbbbbbbbbbbbbbbbbbbb";
    let article_clean = format!("https://www.xiaohongshu.com/explore/{article_note}");
    let article_token = "SECRET_TOKEN_ARTICLE_VIDEO";
    let article_raw = format!("{article_clean}?xsec_token={article_token}&xsec_source=pc_feed");
    let article_payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: article_raw.clone(),
            title: "带视频文章".to_string(),
            site: "xiaohongshu.com".to_string(),
            private_url: Some(article_raw.clone()),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: format!("# 带视频文章\n\n[原笔记]({article_raw})\n"),
            html: format!(r#"<h1>带视频文章</h1><p><a href="{article_raw}">原笔记</a></p>"#),
            text: "带视频文章".to_string(),
            ..Default::default()
        }),
        videos: vec![AttachedVideoPayload {
            id: Some("v1".to_string()),
            page_url: article_raw.clone(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let article_report = lib.save_capture(&article_payload, &mut |_| {}).unwrap();
    assert_eq!(article_report.accepted, 1);
    let article_id = article_report.items[0].clone();
    let article_dir = item_dir_of(&root, &article_id);
    let article_item = lib.item(&article_id).unwrap();
    assert_eq!(article_item.source_url.as_deref(), Some(article_clean.as_str()));
    assert_eq!(
        article_item.source_open_url.as_deref(),
        Some(format!("{article_clean}?xsec_token={article_token}").as_str())
    );
    assert_eq!(article_item.videos[0].page_url, article_clean);
    let article_secrets = [article_token, "xsec_token", "xsec_source"];
    let article_json_text = fs::read_to_string(article_dir.join("item.json")).unwrap();
    let mut article_json_value: serde_json::Value = serde_json::from_str(&article_json_text).unwrap();
    assert_eq!(
        article_json_value["source_open_url"],
        format!("{article_clean}?xsec_token={article_token}")
    );
    article_json_value.as_object_mut().unwrap().remove("source_open_url");
    assert_text_clean(&article_json_value.to_string(), &article_secrets);
    let video_json_text = fs::read_to_string(article_dir.join("video.json")).unwrap();
    assert_text_clean(&video_json_text, &article_secrets);
    let video_json: serde_json::Value = serde_json::from_str(&video_json_text).unwrap();
    assert_eq!(video_json["page_url"], article_clean);
    let article_md = fs::read_to_string(article_dir.join("files/content.md")).unwrap();
    assert_text_clean(&article_md, &article_secrets);
    let article_snapshot = fs::read_to_string(article_dir.join("files/snapshot.html")).unwrap();
    assert_text_clean(&article_snapshot, &article_secrets);

    // Export tree over video + article + images must not contain any token.
    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    assert_no_secret_in_tree(
        &exported.output_dir,
        &[
            token,
            "xsec_token",
            "xsec_source",
            "RAW_ONLY_TOKEN",
            "SECOND_VIDEO_TOKEN_OTHER",
            article_token,
        ],
    );
}

#[test]
fn editing_or_clearing_public_source_url_revalidates_private_open_url() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Fullfold::open(dir.path().join("library")).unwrap();
    let note_id = "6b2a736d000000000902d745";
    let token = "SECRET_TOKEN_EDIT";
    let clean = format!("https://www.xiaohongshu.com/explore/{note_id}");
    let report = lib
        .save_capture(
            &xhs_private_payload(note_id, token, "编辑来源正文"),
            &mut |_| {},
        )
        .unwrap();
    let id = report.items[0].clone();
    assert_eq!(
        lib.item(&id).unwrap().source_open_url.as_deref(),
        Some(format!("{clean}?xsec_token={token}").as_str())
    );

    // Editing to another page clears the old private open URL (no jump back to old note).
    let other = "https://www.xiaohongshu.com/explore/aaaaaaaaaaaaaaaaaaaaaaaa";
    let updated = lib
        .patch(
            &id,
            &Patch {
                source_url: Some(format!("{other}?utm_source=x")),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(updated.source_url.as_deref(), Some(other));
    assert_eq!(updated.source_open_url, None);
    assert_eq!(updated.open_source_url(), Some(other));
    let item_dir = item_dir_of(&dir.path().join("library"), &id);
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(item_dir.join("item.json")).unwrap()).unwrap();
    assert!(json.get("source_open_url").is_none());

    // Clearing source_url also clears private URL.
    let cleared = lib
        .patch(
            &id,
            &Patch {
                source_url: Some("   ".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(cleared.source_url, None);
    assert_eq!(cleared.source_open_url, None);
    assert_eq!(cleared.open_source_url(), None);
    let json: serde_json::Value =
        serde_json::from_slice(&fs::read(item_dir.join("item.json")).unwrap()).unwrap();
    assert!(json.get("source_open_url").is_none());

    // Editing back to the same cleaned note URL keeps a valid minimal private URL if it was still present.
    let report2 = lib
        .save_capture(
            &xhs_private_payload(note_id, "SECRET_TOKEN_EDIT_2", "编辑来源正文 2"),
            &mut |_| {},
        )
        .unwrap();
    let id2 = report2.items[0].clone();
    let kept = lib
        .patch(
            &id2,
            &Patch {
                source_url: Some(format!("{clean}?utm_source=again")),
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(kept.source_url.as_deref(), Some(clean.as_str()));
    assert_eq!(
        kept.source_open_url.as_deref(),
        Some(format!("{clean}?xsec_token=SECRET_TOKEN_EDIT_2").as_str())
    );
}

#[test]
fn duplicate_article_in_trash_warns_without_meta_changes_and_note_merge_is_whole_segment() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Fullfold::open(dir.path().join("library")).unwrap();
    let first = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/note-substring".to_string(),
            title: "备注文章".to_string(),
            site: "example.com".to_string(),
            ..Default::default()
        },
        note: "第一段文章备注".to_string(),
        article: Some(CaptureArticle {
            markdown: "# 备注文章\n\n正文稳定\n".to_string(),
            html: "<h1>备注文章</h1><p>正文稳定</p>".to_string(),
            text: "正文稳定".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&first, &mut |_| {}).unwrap();
    let id = report.items[0].clone();

    // "备注" is a substring of existing note but a different whole segment: must append.
    let dup = lib
        .save_capture(
            &CapturePayload {
                note: "备注".to_string(),
                ..first.clone()
            },
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(dup.duplicates, 1);
    let item = lib.item(&id).unwrap();
    assert_eq!(item.note, "第一段文章备注\n\n备注");
    let dup_again = lib
        .save_capture(
            &CapturePayload {
                note: "备注".to_string(),
                ..first.clone()
            },
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(dup_again.duplicates, 1);
    assert_eq!(lib.item(&id).unwrap().note, "第一段文章备注\n\n备注");

    lib.trash(std::slice::from_ref(&id)).unwrap();
    let trashed = lib
        .save_capture(&first, &mut |_| {})
        .unwrap();
    assert_eq!(trashed.duplicates, 1);
    assert!(
        trashed
            .warnings
            .iter()
            .any(|w| w.contains("回收站") && w.contains("未应用")),
        "warnings={:?}",
        trashed.warnings
    );
    assert!(lib.item(&id).unwrap().deleted_at.is_some());
}
