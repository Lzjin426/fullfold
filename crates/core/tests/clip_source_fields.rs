//! 事项 296：剪藏与收图来源、字段与重复保存修复回归（隔离临时库，不访问真实站点）。

use std::fs;
use std::path::{Path, PathBuf};

use fullfold_core::video::VideoClippingRequest;
use fullfold_core::{
    AttachedVideoPayload, Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload,
    CaptureSource, ChatArchive, ChatBlock, ChatRound, Exif, Fullfold, ItemKind, Patch, QuietDoc,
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
    let snapshot = fs::read_to_string(item_dir.join("files/snapshot.html")).unwrap_or_default();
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
    let snapshot = fs::read_to_string(item_dir.join("files/snapshot.html")).unwrap_or_default();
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

    // 非 full document 片段路径（article::sanitize_html）：协议相对/嵌套/style 同样脱敏。
    let frag_secrets = [
        "SECRET_FRAG_MD_PROTO",
        "SECRET_FRAG_MD_NESTED",
        "SECRET_FRAG_HTML_PROTO",
        "SECRET_FRAG_HTML_NESTED",
        "SECRET_FRAG_STYLE_NESTED",
    ];
    let frag_payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/fragment-vector".to_string(),
            title: "片段向量".to_string(),
            site: "example.com".to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: format!(
                "# 片段向量

[proto](//www.xiaohongshu.com/explore/{note_id}?xsec_token=SECRET_FRAG_MD_PROTO)

[nested](https://example.com/go?u={clean}?xsec_token=SECRET_FRAG_MD_NESTED)
"
            ),
            html: format!(
                r##"<div style="background:url('https://example.com/go?u={clean}?xsec_token=SECRET_FRAG_STYLE_NESTED')">片段正文<a href="//www.xiaohongshu.com/explore/{note_id}?xsec_token=SECRET_FRAG_HTML_PROTO">a</a><a href="https://example.com/go?u={clean}?xsec_token=SECRET_FRAG_HTML_NESTED">b</a></div>"##
            ),
            text: "片段正文".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let frag_report = lib.save_capture(&frag_payload, &mut |_| {}).unwrap();
    assert_eq!(frag_report.accepted, 1);
    let frag_dir = item_dir_of(&root, &frag_report.items[0]);
    let frag_md = fs::read_to_string(frag_dir.join("files/content.md")).unwrap();
    assert_text_clean(&frag_md, &frag_secrets);
    assert!(frag_md.contains(&format!("//www.xiaohongshu.com/explore/{note_id}")));
    assert!(frag_md.contains(&format!("https://example.com/go?u={clean}")));
    let frag_snapshot = fs::read_to_string(frag_dir.join("files/snapshot.html")).unwrap();
    assert_text_clean(&frag_snapshot, &frag_secrets);
    assert!(frag_snapshot.contains(&format!("//www.xiaohongshu.com/explore/{note_id}")));
    assert!(frag_snapshot.contains(&format!("https://example.com/go?u={clean}")));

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

fn assert_json_tree_clean(value: &serde_json::Value, secrets: &[&str], skip_key: Option<&str>) {
    match value {
        serde_json::Value::String(text) => assert_text_clean(text, secrets),
        serde_json::Value::Array(items) => {
            for item in items {
                assert_json_tree_clean(item, secrets, skip_key);
            }
        }
        serde_json::Value::Object(map) => {
            for (key, item) in map {
                if skip_key == Some(key.as_str()) {
                    continue;
                }
                assert_json_tree_clean(item, secrets, skip_key);
            }
        }
        _ => {}
    }
}

#[test]
fn article_vector_scan_preserves_content_and_export_cleans_versions_and_old_record() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let note_id = "6b2a736d000000000902d745";
    let clean = format!("https://www.xiaohongshu.com/explore/{note_id}");
    let private_token = "SECRET_PRIVATE_MIN";
    let raw_private = format!("{clean}?xsec_token={private_token}&xsec_source=pc_feed");
    let tokens = [
        "SECRET_MD_PROTO",
        "SECRET_MD_NESTED",
        "SECRET_MD_NESTED_PCT",
        "SECRET_MD_ENTITY",
        "SECRET_MD_PAREN",
        "SECRET_MD_FRAG",
        "SECRET_MD_FRAG2",
        "SECRET_MD_BOLD",
        "SECRET_MD_DOT",
        "SECRET_MD_CODE",
        "SECRET_MD_PROFILE",
        "SECRET_CSS_PROTO",
        "SECRET_CSS_NESTED",
        "SECRET_HTML_PROTO",
        "SECRET_HTML_NESTED",
        "SECRET_STYLE_PAREN",
        "SECRET_HTML_ENTITY",
        "SECRET_TEXT_FRAG",
        "SECRET_TEXT_DOT",
        "SECRET_FRAG_MD_PROTO",
        "SECRET_FRAG_MD_NESTED",
        "SECRET_FRAG_HTML_PROTO",
        "SECRET_FRAG_HTML_NESTED",
        "SECRET_FRAG_STYLE_NESTED",
    ];
    let markdown = format!(
        r##"# 向量文章

[proto](//www.xiaohongshu.com/explore/{note_id}?xsec_token=SECRET_MD_PROTO)

[nested](https://example.com/go?u={clean}?xsec_token=SECRET_MD_NESTED)

[nested_pct](https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{note_id}%3Fxsec_token%3DSECRET_MD_NESTED_PCT)

[entity](https&#58;//www.xiaohongshu.com/explore/{note_id}?xsec_token=SECRET_MD_ENTITY)

[paren]({clean}?foo=(bar)&xsec_token=SECRET_MD_PAREN)

[frag]({clean}?a=1#xsec_token=SECRET_MD_FRAG)

[frag2]({clean}#section&xsec_token=SECRET_MD_FRAG2)

**{clean}?xsec_token=SECRET_MD_BOLD** 与句末 {clean}?xsec_token=SECRET_MD_DOT.

`{clean}?xsec_token=SECRET_MD_CODE`

合法非 XHS: https://example.com/post?xsec_token=LEGAL_XHS_KEEP&utm_source=keep

合法 XHS 个人页: https://www.xiaohongshu.com/user/profile/alice?tab=notes&xsec_token=SECRET_MD_PROFILE
"##
    );
    let html = format!(
        r##"<!doctype html><html><head><meta charset="utf-8"><title>向量文章</title><style>
.proto {{ background:url(//www.xiaohongshu.com/explore/{note_id}?xsec_token=SECRET_CSS_PROTO); }}
.nested {{ background:url("https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{note_id}%3Fxsec_token%3DSECRET_CSS_NESTED"); }}
.legal {{ background:url("https://example.com/a.png?xsec_token=KEEP_CSS&utm_source=keep"); }}
</style></head><body>
<a href="//www.xiaohongshu.com/explore/{note_id}?xsec_token=SECRET_HTML_PROTO">proto</a>
<a href="https://example.com/go?u={clean}?xsec_token=SECRET_HTML_NESTED">nested</a>
<div style="background:url('{clean}?foo=(bar)&xsec_token=SECRET_STYLE_PAREN')">x</div>
<a href="{clean}?foo=1&amp;xsec_token=SECRET_HTML_ENTITY&amp;utm_source=x">entity</a>
<p>可见 {clean}?a=1#xsec_token=SECRET_TEXT_FRAG 句末 {clean}?xsec_token=SECRET_TEXT_DOT.</p>
<p>合法 https://example.com/legal?xsec_token=KEEP_HTML&utm_source=keep</p>
</body></html>"##
    );
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: clean.clone(),
            title: format!("向量文章 {clean}?xsec_token=SECRET_TITLE"),
            site: "xiaohongshu.com".to_string(),
            author: Some("作者甲".to_string()),
            published_at: Some("2026-01-02".to_string()),
            excerpt: Some(format!("摘要 {clean}?xsec_token=SECRET_EXCERPT")),
            private_url: Some(raw_private),
        },
        note: format!("备注 {clean}?xsec_token=SECRET_NOTE"),
        article: Some(CaptureArticle {
            markdown: markdown.clone(),
            html,
            text: format!("正文 {clean}?xsec_token=SECRET_TEXT"),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let id = report.items[0].clone();
    let item_dir = item_dir_of(&root, &id);
    let all_secrets = [
        private_token,
        "SECRET_TITLE",
        "SECRET_EXCERPT",
        "SECRET_NOTE",
        "SECRET_TEXT",
        tokens[0],
        tokens[1],
        tokens[2],
        tokens[3],
        tokens[4],
        tokens[5],
        tokens[6],
        tokens[7],
        tokens[8],
        tokens[9],
        tokens[10],
        tokens[11],
        tokens[12],
        tokens[13],
        tokens[14],
        tokens[15],
        tokens[16],
        tokens[17],
        tokens[18],
    ];

    let item = lib.item(&id).unwrap();
    assert_eq!(item.source_url.as_deref(), Some(clean.as_str()));
    assert_eq!(
        item.source_open_url.as_deref(),
        Some(format!("{clean}?xsec_token={private_token}").as_str())
    );
    let local_json_text = fs::read_to_string(item_dir.join("item.json")).unwrap();
    let mut local_json: serde_json::Value = serde_json::from_str(&local_json_text).unwrap();
    assert_eq!(
        local_json["source_open_url"],
        format!("{clean}?xsec_token={private_token}")
    );
    local_json.as_object_mut().unwrap().remove("source_open_url");
    assert_json_tree_clean(&local_json, &all_secrets, None);

    let markdown_out = fs::read_to_string(item_dir.join("files/content.md")).unwrap();
    assert_text_clean(&markdown_out, &all_secrets);
    assert!(markdown_out.contains(&format!("**{clean}**")), "{markdown_out}");
    assert!(
        markdown_out.contains(&format!("句末 {clean}.")),
        "句末标点与正文不能丢失：{markdown_out}"
    );
    assert!(
        markdown_out.contains(&format!("[paren]({clean}?foo=(bar))")),
        "平衡括号与合法参数需保留：{markdown_out}"
    );
    assert!(
        markdown_out.contains(&format!("[proto](//www.xiaohongshu.com/explore/{note_id})")),
        "{markdown_out}"
    );
    assert!(
        markdown_out.contains(&format!(
            "[entity](https&#58;//www.xiaohongshu.com/explore/{note_id})"
        )),
        "{markdown_out}"
    );
    assert!(
        markdown_out.contains(&format!("[nested](https://example.com/go?u={clean})")),
        "{markdown_out}"
    );
    assert!(
        markdown_out.contains(&format!("[frag]({clean}?a=1)")),
        "{markdown_out}"
    );
    assert!(
        markdown_out.contains(&format!("[frag2]({clean}#section)")),
        "{markdown_out}"
    );
    assert!(
        markdown_out.contains("https://example.com/post?xsec_token=LEGAL_XHS_KEEP&utm_source=keep"),
        "非 XHS 合法参数必须保留：{markdown_out}"
    );
    assert!(
        markdown_out.contains("https://www.xiaohongshu.com/user/profile/alice?tab=notes"),
        "XHS 个人页合法 tab 参数必须保留：{markdown_out}"
    );

    let snapshot = fs::read_to_string(item_dir.join("files/snapshot.html")).unwrap_or_default();
    assert_text_clean(&snapshot, &all_secrets);
    assert!(snapshot.contains("KEEP_CSS"), "CSS 合法参数保留：{snapshot}");
    assert!(snapshot.contains("KEEP_HTML"), "HTML 合法参数保留：{snapshot}");
    assert!(snapshot.contains(&format!("//www.xiaohongshu.com/explore/{note_id}")));
    assert!(snapshot.contains(&format!("https://example.com/go?u={clean}")));

    let quiet_md = lib.export_quiet_markdown(&id, false).unwrap().markdown;
    let quiet_xml = lib.export_quiet_docxml(&id, false).unwrap().xml;
    let exported_md = lib
        .article_markdown_for_export(&id, false, "zh-CN")
        .unwrap()
        .unwrap();
    assert_text_clean(&quiet_md, &all_secrets);
    assert_text_clean(&quiet_xml, &all_secrets);
    assert_text_clean(&exported_md, &all_secrets);

    // 新保存的 Quiet 版本必须清洗；旧版本本地文件不迁移改写。
    lib.quiet_link(
        &id,
        QuietDoc {
            library: "doc".to_string(),
            library_path: "/tmp/quiet-doc".to_string(),
            path: "doc/inbox/vector.xml".to_string(),
            last_rev: "rev-1".to_string(),
            last_synced_at: 1_700_000_000_000,
            ..Default::default()
        },
    )
    .unwrap();
    let new_version = lib
        .quiet_save_version(
            &id,
            "rev-2",
            "doc/inbox/vector.xml",
            1_700_000_000_100,
            &format!("# 版本\n\n{clean}?xsec_token=SECRET_VERSION_NEW\n"),
            true,
        )
        .unwrap();
    let new_version_text = fs::read_to_string(item_dir.join("versions").join(&new_version.file)).unwrap();
    assert_text_clean(&new_version_text, &["SECRET_VERSION_NEW"]);
    assert!(new_version_text.contains(&clean));

    let legacy_version_path = item_dir.join("versions/legacy-old.md");
    let legacy_version_text = format!("<!-- old version -->\n\n{clean}?xsec_token=SECRET_OLD_VERSION\n");
    fs::write(&legacy_version_path, legacy_version_text.as_bytes()).unwrap();

    // 远端写回：旧正文备份版本也要清洗，旧本地版本文件保持不变。
    let legacy_local_content = format!("# 旧本地正文\n\n{clean}?xsec_token=SECRET_OLD_LOCAL\n");
    fs::write(item_dir.join("files/content.md"), legacy_local_content.as_bytes()).unwrap();
    lib.quiet_apply_remote(
        &id,
        &format!("# 远端新正文\n\n{clean}?xsec_token=SECRET_REMOTE\n"),
        "rev-3",
        1_700_000_000_200,
    )
    .unwrap();
    let content_after_remote = fs::read_to_string(item_dir.join("files/content.md")).unwrap();
    assert_text_clean(&content_after_remote, &["SECRET_OLD_LOCAL", "SECRET_REMOTE"]);
    for entry in fs::read_dir(item_dir.join("versions")).unwrap().flatten() {
        if entry.path().file_name().and_then(|n| n.to_str()) == Some("legacy-old.md") {
            continue;
        }
        let text = fs::read_to_string(entry.path()).unwrap();
        assert_text_clean(&text, &["SECRET_OLD_LOCAL", "SECRET_REMOTE"]);
    }
    assert_eq!(
        fs::read(&legacy_version_path).unwrap(),
        legacy_version_text.as_bytes(),
        "旧版本本地字节不得被迁移改写"
    );

    // 同笔记不同 token 重复保存命中重复，不改旧记录与旧私有最小 token。
    let before_dup = fs::read(item_dir.join("item.json")).unwrap();
    let dup = lib
        .save_capture(
            &CapturePayload {
                source: CaptureSource {
                    private_url: Some(format!("{clean}?xsec_token=SECOND_PRIVATE_TOKEN")),
                    ..payload.source.clone()
                },
                note: String::new(),
                ..payload.clone()
            },
            &mut |_| {},
        )
        .unwrap();
    assert_eq!(dup.duplicates, 1);
    assert_eq!(dup.items, vec![id.clone()]);
    assert_eq!(fs::read(item_dir.join("item.json")).unwrap(), before_dup);
    assert_eq!(
        lib.item(&id).unwrap().source_open_url.as_deref(),
        Some(format!("{clean}?xsec_token={private_token}").as_str())
    );

    // 模拟旧记录公开字段/正文/版本含 token：导出只清洗副本，本地旧字节保持原样。
    let old_local_content = format!("# 旧记录正文\n\n{clean}?xsec_token=SECRET_OLD_CONTENT\n");
    fs::write(item_dir.join("files/content.md"), old_local_content.as_bytes()).unwrap();
    let mut old_item_json: serde_json::Value = serde_json::from_slice(&before_dup).unwrap();
    old_item_json["note"] = serde_json::Value::String(format!(
        "旧记录备注 {clean}?xsec_token=SECRET_OLD_ITEM"
    ));
    old_item_json["source_url"] = serde_json::Value::String(format!(
        "{clean}?xsec_token=SECRET_OLD_ITEM_SRC&xsec_source=pc_feed"
    ));
    old_item_json["tags"] = serde_json::json!([
        format!("旧标签 {clean}?xsec_token=SECRET_OLD_ITEM_TAG")
    ]);
    let old_item_bytes = serde_json::to_vec_pretty(&old_item_json).unwrap();
    fs::write(item_dir.join("item.json"), &old_item_bytes).unwrap();
    let old_version_bytes = fs::read(&legacy_version_path).unwrap();
    let old_snapshot_bytes = fs::read(item_dir.join("files/snapshot.html")).unwrap();

    // 旧记录经各公开导出入口读取时同样必须脱敏，但不得回写旧文件。
    let legacy_export_md = lib
        .article_markdown_for_export(&id, false, "zh-CN")
        .unwrap()
        .unwrap();
    assert_text_clean(
        &legacy_export_md,
        &["SECRET_OLD_CONTENT", "SECRET_OLD_ITEM", "SECRET_OLD_VERSION"],
    );
    let legacy_quiet_md = lib.export_quiet_markdown(&id, false).unwrap().markdown;
    let legacy_quiet_xml = lib.export_quiet_docxml(&id, false).unwrap().xml;
    assert_text_clean(
        &legacy_quiet_md,
        &["SECRET_OLD_CONTENT", "SECRET_OLD_ITEM", "SECRET_OLD_VERSION"],
    );
    assert_text_clean(
        &legacy_quiet_xml,
        &["SECRET_OLD_CONTENT", "SECRET_OLD_ITEM", "SECRET_OLD_VERSION"],
    );

    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    let export_secrets = [
        private_token,
        "SECOND_PRIVATE_TOKEN",
        "SECRET_VERSION_NEW",
        "SECRET_OLD_VERSION",
        "SECRET_OLD_LOCAL",
        "SECRET_REMOTE",
        "SECRET_OLD_CONTENT",
        "SECRET_OLD_ITEM",
        "SECRET_OLD_ITEM_SRC",
        "SECRET_OLD_ITEM_TAG",
        "SECRET_TITLE",
        "SECRET_NOTE",
        "SECRET_MD_PROTO",
        "SECRET_MD_NESTED",
        "SECRET_MD_NESTED_PCT",
        "SECRET_MD_ENTITY",
        "SECRET_MD_PAREN",
        "SECRET_MD_FRAG",
        "SECRET_MD_FRAG2",
        "SECRET_MD_BOLD",
        "SECRET_MD_DOT",
        "SECRET_MD_CODE",
        "SECRET_MD_PROFILE",
        "SECRET_CSS_PROTO",
        "SECRET_CSS_NESTED",
        "SECRET_HTML_PROTO",
        "SECRET_HTML_NESTED",
        "SECRET_STYLE_PAREN",
        "SECRET_HTML_ENTITY",
        "SECRET_TEXT_FRAG",
        "SECRET_TEXT_DOT",
    ];
    assert_no_secret_in_tree(&exported.output_dir, &export_secrets);
    let exported_item_dir = exported
        .output_dir
        .join("library")
        .join(item_dir.strip_prefix(&root).unwrap());
    let exported_item: serde_json::Value =
        serde_json::from_slice(&fs::read(exported_item_dir.join("item.json")).unwrap()).unwrap();
    assert!(exported_item.get("source_open_url").is_none());
    assert_json_tree_clean(&exported_item, &export_secrets, None);
    let exported_manifest = fs::read_to_string(exported.output_dir.join("manifest.json")).unwrap();
    assert_text_clean(&exported_manifest, &export_secrets);
    let exported_markdown = fs::read_to_string(exported_item_dir.join("files/content.md")).unwrap();
    assert_text_clean(&exported_markdown, &export_secrets);
    assert!(exported_markdown.contains("旧记录正文"));
    let exported_old_version = fs::read_to_string(exported_item_dir.join("versions/legacy-old.md")).unwrap();
    assert_text_clean(&exported_old_version, &export_secrets);
    assert!(exported_old_version.contains(&clean));

    assert_eq!(fs::read(item_dir.join("item.json")).unwrap(), old_item_bytes);
    assert_eq!(
        fs::read(item_dir.join("files/content.md")).unwrap(),
        old_local_content.as_bytes()
    );
    assert_eq!(fs::read(&legacy_version_path).unwrap(), old_version_bytes);
    assert_eq!(
        fs::read(item_dir.join("files/snapshot.html")).unwrap(),
        old_snapshot_bytes
    );

    // Obsidian 渲染同样复用核心清洗器并保留 Markdown 后缀/标点。
    let obs_title = format!("标题 {clean}?xsec_token=SECRET_OBS_TITLE");
    let obs_source = format!("{clean}?xsec_token=SECRET_OBS_SRC");
    let obs_body = format!("正文 {clean}?xsec_token=SECRET_OBS_BODY **{clean}?xsec_token=SECRET_OBS_BOLD**.");
    let obs_note = format!("备注 {clean}?xsec_token=SECRET_OBS_NOTE");
    let obs_tags: Vec<String> = Vec::new();
    let obs = fullfold_core::obsidian_export::render_note(
        &fullfold_core::obsidian_export::ObsidianNote {
            title: &obs_title,
            body: &obs_body,
            source_url: Some(&obs_source),
            author: None,
            published_at: None,
            tags: &obs_tags,
            added_at: None,
            note: &obs_note,
            cover: None,
            highlights: &[],
            include_highlights: false,
        },
        &[],
        Path::new("/tmp/note"),
        Path::new("/tmp/assets"),
    );
    assert_text_clean(
        &obs,
        &[
            "SECRET_OBS_TITLE",
            "SECRET_OBS_SRC",
            "SECRET_OBS_BODY",
            "SECRET_OBS_BOLD",
            "SECRET_OBS_NOTE",
        ],
    );
    assert!(obs.contains(&format!("**{clean}**.")), "Markdown 强调与句末标点需保留：{obs}");
}

fn chat_round_one(clean: &str) -> ChatRound {
    ChatRound {
        index: 0,
        question: format!("问题 **{clean}?xsec_token=CHAT_Q1** 结束."),
        answer: vec![
            ChatBlock {
                kind: "paragraph".to_string(),
                text: format!("回答 {clean}?xsec_token=CHAT_ANS1 &amp; 尾."),
                lang: Some(format!("{clean}?xsec_token=CHAT_LANG1")),
                url: None,
                local_path: None,
                prompt: Some(format!("{clean}?xsec_token=CHAT_PROMPT1")),
                alt: Some(format!("{clean}?xsec_token=CHAT_ALT1")),
                title: Some(format!("{clean}?xsec_token=CHAT_BTITLE1")),
                ..Default::default()
            },
            ChatBlock {
                kind: "source".to_string(),
                text: format!("来源 {clean}?xsec_token=CHAT_SRC1"),
                url: Some(format!("{clean}?xsec_token=CHAT_URL1")),
                ..Default::default()
            },
        ],
    }
}

fn chat_archive(
    clean: &str,
    title_token: &str,
    model_token: &str,
    platform_token: &str,
    clip_token: &str,
    rounds: Vec<ChatRound>,
) -> ChatArchive {
    ChatArchive {
        platform: "chatgpt".to_string(),
        platform_label: format!("Chat https://xiaohongshu.com/?xsec_token={platform_token}"),
        model: Some(format!("{clean}?xsec_token={model_token}")),
        title: format!("对话 {clean}?xsec_token={title_token}"),
        source_url: "https://chatgpt.com/c/vector-chat".to_string(),
        scope: "whole".to_string(),
        rounds,
        clip: Some(format!("摘录 {clean}?xsec_token={clip_token}")),
        captured_at: "2026-12-25T13:00:00.000Z".to_string(),
        updated_at: "2026-12-25T13:00:00.000Z".to_string(),
    }
}

fn chat_payload(archive: ChatArchive) -> CapturePayload {
    CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: archive.source_url.clone(),
            title: archive.title.clone(),
            site: "chatgpt.com".to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: fullfold_core::chat::render_markdown(&archive),
            html: String::new(),
            text: "对话正文".to_string(),
            chat: Some(archive),
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[test]
fn chat_structured_fields_first_save_and_continuation_are_clean_in_local_and_export() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let note_id = "6b2a736d000000000902d745";
    let clean = format!("https://www.xiaohongshu.com/explore/{note_id}");
    let secrets1 = [
        "CHAT_TITLE1",
        "CHAT_MODEL1",
        "CHAT_PLATFORM1",
        "CHAT_CLIP1",
        "CHAT_Q1",
        "CHAT_ANS1",
        "CHAT_LANG1",
        "CHAT_PROMPT1",
        "CHAT_ALT1",
        "CHAT_BTITLE1",
        "CHAT_SRC1",
        "CHAT_URL1",
    ];
    let first = chat_archive(&clean, "CHAT_TITLE1", "CHAT_MODEL1", "CHAT_PLATFORM1", "CHAT_CLIP1", vec![chat_round_one(&clean)]);
    let report = lib.save_capture(&chat_payload(first), &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let id = report.items[0].clone();
    let item_dir = item_dir_of(&root, &id);
    let content = fs::read_to_string(item_dir.join("files/content.md")).unwrap();
    assert_text_clean(&content, &secrets1);
    assert!(content.contains(&format!("**{clean}**")), "{content}");
    assert!(content.contains("结束."), "{content}");
    let json_text = fs::read_to_string(item_dir.join("item.json")).unwrap();
    let json: serde_json::Value = serde_json::from_str(&json_text).unwrap();
    assert_json_tree_clean(&json, &secrets1, None);
    let chat = lib.item_chat(&id).unwrap().expect("chat stored");
    assert_eq!(chat.rounds.len(), 1);
    assert_json_tree_clean(&serde_json::to_value(&chat).unwrap(), &secrets1, None);

    // 对话续存：旧轮保留 + 新轮结构化字段全部清洗。
    let secrets2 = [
        "CHAT2_TITLE",
        "CHAT2_MODEL",
        "CHAT2_PLATFORM",
        "CHAT2_CLIP",
        "CHAT2_Q",
        "CHAT2_ANS",
        "CHAT2_LANG",
        "CHAT2_PROMPT",
        "CHAT2_ALT",
        "CHAT2_BTITLE",
        "CHAT2_SRC",
        "CHAT2_URL",
        "CHAT2_CAPTURE_TIME",
    ];
    let round2 = ChatRound {
        index: 1,
        question: format!("问题二 **{clean}?xsec_token=CHAT2_Q** 结束."),
        answer: vec![
            ChatBlock {
                kind: "paragraph".to_string(),
                text: format!("回答二 {clean}?xsec_token=CHAT2_ANS &amp; 尾."),
                lang: Some(format!("{clean}?xsec_token=CHAT2_LANG")),
                url: None,
                local_path: None,
                prompt: Some(format!("{clean}?xsec_token=CHAT2_PROMPT")),
                alt: Some(format!("{clean}?xsec_token=CHAT2_ALT")),
                title: Some(format!("{clean}?xsec_token=CHAT2_BTITLE")),
                ..Default::default()
            },
            ChatBlock {
                kind: "source".to_string(),
                text: format!("来源二 {clean}?xsec_token=CHAT2_SRC"),
                url: Some(format!("{clean}?xsec_token=CHAT2_URL")),
                ..Default::default()
            },
        ],
    };
    let mut incoming = chat_archive(
        &clean,
        "CHAT2_TITLE",
        "CHAT2_MODEL",
        "CHAT2_PLATFORM",
        "CHAT2_CLIP",
        vec![chat_round_one(&clean), round2],
    );
    incoming.source_url = "https://chatgpt.com/c/vector-chat?xsec_token=CHAT2_SRC_QUERY".to_string();
    incoming.captured_at = format!("2026-12-25T13:00:00.000Z {clean}?xsec_token=CHAT2_CAPTURE_TIME");
    let cont = lib.save_capture(&chat_payload(incoming), &mut |_| {}).unwrap();
    assert_eq!(cont.accepted, 1, "chat continuation should update in place");
    assert_eq!(cont.duplicates, 0);
    assert_eq!(cont.items, vec![id.clone()]);
    let content2 = fs::read_to_string(item_dir.join("files/content.md")).unwrap();
    assert_text_clean(&content2, &secrets1);
    assert_text_clean(&content2, &secrets2);
    assert!(content2.contains(&format!("**{clean}**")), "{content2}");
    assert!(content2.contains("问题二"), "{content2}");
    let json2: serde_json::Value =
        serde_json::from_slice(&fs::read(item_dir.join("item.json")).unwrap()).unwrap();
    assert_json_tree_clean(&json2, &secrets1, None);
    assert_json_tree_clean(&json2, &secrets2, None);
    let chat2 = lib.item_chat(&id).unwrap().unwrap();
    assert_eq!(chat2.rounds.len(), 2);
    assert_json_tree_clean(&serde_json::to_value(&chat2).unwrap(), &secrets1, None);
    assert_json_tree_clean(&serde_json::to_value(&chat2).unwrap(), &secrets2, None);

    let before_local = fs::read(item_dir.join("item.json")).unwrap();
    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    let all_secrets = [
        secrets1.as_slice(),
        secrets2.as_slice(),
        &["CHAT2_SRC_QUERY"][..],
    ]
    .concat();
    assert_no_secret_in_tree(&exported.output_dir, &all_secrets);
    let exported_item_dir = exported
        .output_dir
        .join("library")
        .join(item_dir.strip_prefix(&root).unwrap());
    let exported_item: serde_json::Value =
        serde_json::from_slice(&fs::read(exported_item_dir.join("item.json")).unwrap()).unwrap();
    assert_json_tree_clean(&exported_item, &all_secrets, None);
    assert_eq!(fs::read(item_dir.join("item.json")).unwrap(), before_local);
}

fn assert_no_secret_bytes_in_tree(root: &Path, secrets: &[&str]) {
    fn walk(path: &Path, secrets: &[&str]) {
        if path.is_dir() {
            for entry in fs::read_dir(path).unwrap().flatten() {
                walk(&entry.path(), secrets);
            }
            return;
        }
        let Ok(bytes) = fs::read(path) else {
            return;
        };
        for secret in secrets {
            let utf8 = secret.as_bytes().to_vec();
            let utf16le: Vec<u8> = secret
                .encode_utf16()
                .flat_map(|unit| unit.to_le_bytes())
                .collect();
            let utf16be: Vec<u8> = secret
                .encode_utf16()
                .flat_map(|unit| unit.to_be_bytes())
                .collect();
            for needle in [&utf8, &utf16le, &utf16be] {
                if !needle.is_empty() && bytes.windows(needle.len()).any(|window| window == needle.as_slice()) {
                    panic!("secret `{secret}` leaked in {}", path.display());
                }
            }
        }
    }
    walk(root, secrets);
}

fn decode_utf16_file(bytes: &[u8], little_endian: bool) -> String {
    let (bom, payload) = if little_endian {
        (&[0xFFu8, 0xFE][..], &bytes[2..])
    } else {
        (&[0xFEu8, 0xFF][..], &bytes[2..])
    };
    assert!(bytes.starts_with(bom), "missing UTF-16 BOM");
    let units: Vec<u16> = payload
        .chunks_exact(2)
        .map(|chunk| {
            if little_endian {
                u16::from_le_bytes([chunk[0], chunk[1]])
            } else {
                u16::from_be_bytes([chunk[0], chunk[1]])
            }
        })
        .collect();
    String::from_utf16(&units).unwrap()
}

#[test]
fn export_copy_scrubs_large_and_utf16_version_and_text_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/large-export".to_string(),
            title: "大文件导出".to_string(),
            site: "example.com".to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: "# 大文件导出\n\n正文".to_string(),
            html: "<p>正文</p>".to_string(),
            text: "正文".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    let item_dir = item_dir_of(&root, &id);
    fs::create_dir_all(item_dir.join("versions")).unwrap();
    fs::create_dir_all(item_dir.join("files")).unwrap();

    let large_token = "SECRET_LARGE_R4_TOKEN";
    let mut large = String::with_capacity(16 * 1024 * 1024 + 200);
    large.push_str("# legacy version\n\nhttps://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=");
    large.push_str(large_token);
    large.push('\n');
    while large.len() < 16 * 1024 * 1024 + 64 {
        large.push('A');
    }
    let large_path = item_dir.join("versions/large.md");
    fs::write(&large_path, large.as_bytes()).unwrap();

    let le_token = "SECRET_UTF16LE_R4";
    let le_text = format!(
        "legacy LE https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token={le_token}\n中文保留\n"
    );
    let mut le_bytes = vec![0xFF, 0xFE];
    for unit in le_text.encode_utf16() {
        le_bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let le_path = item_dir.join("versions/utf16.md");
    fs::write(&le_path, &le_bytes).unwrap();

    let be_token = "SECRET_UTF16BE_R4";
    let be_text = format!(
        "legacy BE https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token={be_token}\n"
    );
    let mut be_bytes = vec![0xFE, 0xFF];
    for unit in be_text.encode_utf16() {
        be_bytes.extend_from_slice(&unit.to_be_bytes());
    }
    let be_path = item_dir.join("versions/utf16be.md");
    fs::write(&be_path, &be_bytes).unwrap();

    let notes_token = "SECRET_UTF16_NOTES";
    let notes_text = format!(
        "notes https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token={notes_token}\n"
    );
    let mut notes_bytes = vec![0xFF, 0xFE];
    for unit in notes_text.encode_utf16() {
        notes_bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let notes_path = item_dir.join("files/notes.txt");
    fs::write(&notes_path, &notes_bytes).unwrap();

    let large_before = fs::read(&large_path).unwrap();
    let le_before = fs::read(&le_path).unwrap();
    let be_before = fs::read(&be_path).unwrap();
    let notes_before = fs::read(&notes_path).unwrap();

    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    let secrets = [large_token, le_token, be_token, notes_token];
    assert_no_secret_in_tree(&exported.output_dir, &secrets);
    assert_no_secret_bytes_in_tree(&exported.output_dir, &secrets);

    let exported_item_dir = exported
        .output_dir
        .join("library")
        .join(item_dir.strip_prefix(&root).unwrap());
    let exported_large = fs::read(exported_item_dir.join("versions/large.md")).unwrap();
    assert!(exported_large.len() > 16 * 1024 * 1024);
    assert_text_clean(&String::from_utf8_lossy(&exported_large), &secrets);
    assert!(String::from_utf8_lossy(&exported_large).contains("# legacy version"));
    let exported_le = fs::read(exported_item_dir.join("versions/utf16.md")).unwrap();
    let exported_le_text = decode_utf16_file(&exported_le, true);
    assert_text_clean(&exported_le_text, &secrets);
    assert!(exported_le_text.contains("legacy LE"));
    assert!(exported_le_text.contains("中文保留"));
    let exported_be = fs::read(exported_item_dir.join("versions/utf16be.md")).unwrap();
    let exported_be_text = decode_utf16_file(&exported_be, false);
    assert_text_clean(&exported_be_text, &secrets);
    assert!(exported_be_text.contains("legacy BE"));
    let exported_notes = fs::read(exported_item_dir.join("files/notes.txt")).unwrap();
    let exported_notes_text = decode_utf16_file(&exported_notes, true);
    assert_text_clean(&exported_notes_text, &secrets);
    assert!(exported_notes_text.contains("notes"));

    // 本地旧文件字节保持不变（仅在导出副本脱敏）。
    assert_eq!(fs::read(&large_path).unwrap(), large_before);
    assert_eq!(fs::read(&le_path).unwrap(), le_before);
    assert_eq!(fs::read(&be_path).unwrap(), be_before);
    assert_eq!(fs::read(&notes_path).unwrap(), notes_before);
}

#[test]
fn legacy_record_reads_index_api_and_search_use_public_projection_without_touching_local_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/legacy-index-r4".to_string(),
            title: "旧记录索引".to_string(),
            site: "example.com".to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: "# 旧记录\n\n正文".to_string(),
            html: "<p>正文</p>".to_string(),
            text: "正文".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    let item_dir = item_dir_of(&root, &id);
    drop(lib);

    let note_id = "6b2a736d000000000902d745";
    let token = "SECRET_LEGACY_R4_TOKEN";
    let raw = format!("https://www.xiaohongshu.com/explore/{note_id}?xsec_token={token}");
    let item_path = item_dir.join("item.json");
    let mut value: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&item_path).unwrap()).unwrap();
    value["title"] = serde_json::Value::String(format!("旧标题 {raw}"));
    value["source_url"] = serde_json::Value::String(raw.clone());
    value["note"] = serde_json::Value::String(format!("旧备注 {raw} 第二段"));
    value["excerpt"] = serde_json::Value::String(format!("旧摘要 {raw}"));
    value["tags"] = serde_json::json!([format!("旧标签 {raw}")]);
    value["highlights"] = serde_json::json!([{
        "id": "hl_legacy_r4",
        "start": 0,
        "end": 2,
        "quote": "旧记录",
        "color": "yellow",
        "note": format!("旧批注 {raw}"),
        "prefix": "",
        "suffix": "",
        "created_at": 1_700_000_000_000i64
    }]);
    value["chat"] = serde_json::json!({
        "platform": "deepseek",
        "platform_label": "DeepSeek",
        "model": format!("model {raw}"),
        "title": format!("旧对话 {raw}"),
        "source_url": "https://chat.deepseek.com/a/chat/s/legacy",
        "scope": "whole",
        "rounds": [{
            "index": 0,
            "question": format!("旧问题 {raw}"),
            "answer": [{
                "kind": "paragraph",
                "text": format!("旧回答 {raw}"),
                "prompt": format!("旧提示 {raw}"),
                "alt": format!("旧替代 {raw}"),
                "title": format!("旧块标题 {raw}")
            }]
        }],
        "clip": format!("旧片段 {raw}"),
        "captured_at": "2026-01-01T00:00:00.000Z",
        "updated_at": "2026-01-01T00:00:00.000Z"
    });
    fs::write(&item_path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
    let content_path = item_dir.join("files/content.md");
    let content = format!("# 旧记录 {raw}\n\n旧正文 {raw}\n");
    fs::write(&content_path, content.as_bytes()).unwrap();
    let item_before = fs::read(&item_path).unwrap();
    let content_before = fs::read(&content_path).unwrap();

    let meta = root.join(".fullfold");
    for name in ["index.db", "index.db-wal", "index.db-shm"] {
        let _ = fs::remove_file(meta.join(name));
    }
    let lib2 = Fullfold::open(&root).unwrap();
    assert_eq!(fs::read(&item_path).unwrap(), item_before, "旧 item.json 字节不得修改");
    assert_eq!(fs::read(&content_path).unwrap(), content_before, "旧 content.md 字节不得修改");

    let item = lib2.item(&id).unwrap();
    assert_text_clean(&item.title, &[token]);
    assert_text_clean(&item.note, &[token]);
    assert_text_clean(item.source_url.as_deref().unwrap_or(""), &[token]);
    assert_text_clean(item.excerpt.as_deref().unwrap_or(""), &[token]);
    for tag in &item.tags {
        assert_text_clean(tag, &[token]);
    }
    for highlight in &item.highlights {
        assert_text_clean(&highlight.note, &[token]);
    }
    let chat = lib2.item_chat(&id).unwrap().expect("legacy chat readable");
    let chat_json = serde_json::to_value(&chat).unwrap();
    assert_json_tree_clean(&chat_json, &[token], None);
    let article = lib2.article(&id).unwrap();
    assert_text_clean(&article.text, &[token]);
    let public_markdown = lib2.article_markdown(&id).unwrap();
    assert_text_clean(&public_markdown, &[token]);
    assert!(public_markdown.contains("# 旧记录"), "{public_markdown}");
    let raw_snapshot = fs::read_to_string(item_dir.join("files/snapshot.html")).unwrap_or_default();
    assert!(
        !fullfold_core::sanitize_public_snapshot_html(&raw_snapshot).contains(token),
        "public snapshot helper leaked"
    );
    assert_eq!(fs::read(&item_path).unwrap(), item_before, "helper 不得写回旧 item.json");
    assert_eq!(fs::read(&content_path).unwrap(), content_before, "helper 不得写回旧 content.md");

    let conn = rusqlite::Connection::open(meta.join("index.db")).unwrap();
    let row: (String, Option<String>, String, String, String, String) = conn
        .query_row(
            "SELECT title, source_url, search, IFNULL(note,''),
                    IFNULL(article_text,''),
                    IFNULL((SELECT GROUP_CONCAT(tag) FROM item_tags WHERE item_id=?1),'')
             FROM items WHERE id=?1",
            rusqlite::params![&id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
        )
        .unwrap();
    assert_text_clean(&row.0, &[token]);
    assert_text_clean(row.1.as_deref().unwrap_or(""), &[token]);
    assert_text_clean(&row.2.to_lowercase(), &[token.to_lowercase().as_str()]);
    assert_text_clean(&row.3, &[token]);
    assert_text_clean(&row.4, &[token]);
    assert_text_clean(&row.5, &[token]);
    let fts: String = conn
        .query_row(
            "SELECT search FROM items_fts WHERE id=?1",
            rusqlite::params![&id],
            |r| r.get(0),
        )
        .unwrap();
    assert_text_clean(&fts.to_lowercase(), &[token.to_lowercase().as_str()]);
    let body_fts: String = conn
        .query_row(
            "SELECT IFNULL(body,'') FROM items_fts_body WHERE id=?1",
            rusqlite::params![&id],
            |r| r.get(0),
        )
        .unwrap_or_default();
    assert_text_clean(&body_fts, &[token]);
    drop(conn);

    let page = lib2
        .query(
            &fullfold_core::Filter::default(),
            fullfold_core::Sort::AddedDesc,
            0,
            10,
        )
        .unwrap();
    assert_eq!(page.items.len(), 1);
    assert_text_clean(&page.items[0].title, &[token]);
    assert_text_clean(page.items[0].source_url.as_deref().unwrap_or(""), &[token]);
    assert_text_clean(page.items[0].excerpt.as_deref().unwrap_or(""), &[token]);
    for tag in &page.items[0].tags {
        assert_text_clean(tag, &[token]);
    }
    let groups = lib2.search_groups(token, None, 10).unwrap();
    assert!(groups.title_hits.is_empty());
    assert!(groups.body_hits.is_empty());
    let groups_old = lib2.search_groups("旧回答", None, 10).unwrap();
    for hit in groups_old
        .title_hits
        .iter()
        .map(|item| item.title.clone())
        .chain(groups_old.body_hits.iter().map(|hit| hit.title.clone()))
        .chain(groups_old.body_hits.iter().map(|hit| hit.snippet.clone()))
    {
        assert_text_clean(&hit, &[token]);
    }

    let exported_md = lib2
        .article_markdown_for_export(&id, false, "zh-CN")
        .unwrap()
        .unwrap();
    let quiet_md = lib2.export_quiet_markdown(&id, false).unwrap().markdown;
    let quiet_xml = lib2.export_quiet_docxml(&id, false).unwrap().xml;
    for text in [exported_md.as_str(), quiet_md.as_str(), quiet_xml.as_str()] {
        assert_text_clean(text, &[token]);
    }

    // patch 后 returned item / SQLite 同样脱敏（同时写入本地记录的新公开字段）。
    let patched = lib2
        .patch(
            &id,
            &Patch {
                favorite: Some(true),
                ..Default::default()
            },
        )
        .unwrap();
    assert_text_clean(&patched.title, &[token]);
    assert_text_clean(&patched.note, &[token]);
    assert_text_clean(patched.source_url.as_deref().unwrap_or(""), &[token]);
    assert_text_clean(patched.excerpt.as_deref().unwrap_or(""), &[token]);
    let conn = rusqlite::Connection::open(meta.join("index.db")).unwrap();
    let row2: (Option<String>, String, String) = conn
        .query_row(
            "SELECT source_url, search, IFNULL((SELECT GROUP_CONCAT(tag) FROM item_tags WHERE item_id=?1),'') FROM items WHERE id=?1",
            rusqlite::params![&id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_text_clean(row2.0.as_deref().unwrap_or(""), &[token]);
    assert_text_clean(&row2.1, &[token]);
    assert_text_clean(&row2.2, &[token]);
}

fn assert_no_prefix_in_tree(root: &Path, prefix: &str) {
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
        let text = String::from_utf8_lossy(&bytes);
        assert!(
            !text.contains(prefix),
            "secret prefix `{prefix}` leaked in {}",
            path.display()
        );
    }
}

#[test]
fn boundary_round4_public_tree_matrix_scrubs_all_vectors_and_preserves_legit() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let note_id = "6b2a736d000000000902d745";
    let clean = format!("https://www.xiaohongshu.com/explore/{note_id}");
    let vectors: Vec<(&str, String)> = vec![
        ("HOST_DOT", format!("https://www.xiaohongshu.com./explore/{note_id}?xsec_token=SECRET_R4_HOST_DOT")),
        ("HOST_PCT", format!("https://%77ww.xiaohongshu.com/explore/{note_id}?xsec_token=SECRET_R4_HOST_PCT")),
        ("HOST_CASE", format!("https://WWW.XIAOHONGSHU.COM/explore/{note_id}?xsec_token=SECRET_R4_HOST_CASE")),
        ("HOST_UNICODE", format!("https://www。xiaohongshu。com/explore/{note_id}?xsec_token=SECRET_R4_HOST_UNICODE")),
        ("HOST_FULLWIDTH", format!("https://ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/{note_id}?xsec_token=SECRET_R4_HOST_FULLWIDTH")),
        ("HOST_PUNY", format!("https://xn--xiaohongshu-9za.com/explore/{note_id}?xsec_token=SECRET_R4_HOST_PUNY")),
        ("NESTED_PATH", format!("https://example.com/redirect/https://www.xiaohongshu.com/explore/{note_id}?xsec_token=SECRET_R4_NESTED_PATH")),
        ("NESTED_PATH_PCT", format!("https://example.com/redirect/https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{note_id}%3Fxsec_token%3DSECRET_R4_NESTED_PATH_PCT")),
        ("FTP_OUTER", format!("ftp://example.com/go?u=https://www.xiaohongshu.com/explore/{note_id}?xsec_token=SECRET_R4_FTP_OUTER")),
        ("IDN_OUTER", format!("https://例子.com/go?u=https://www.xiaohongshu.com/explore/{note_id}?xsec_token=SECRET_R4_IDN_OUTER")),
        ("APOS", format!("{clean}?q=it's&xsec_token=SECRET_R4_APOS")),
        ("BRACE", format!("{clean}?q={{a}}&xsec_token=SECRET_R4_BRACE")),
        ("UNBAL", format!("{clean}?q=)&xsec_token=SECRET_R4_UNBAL")),
        ("BACKSLASH", format!(r"https://www.xiaohongshu.com\explore\{note_id}?xsec_token=SECRET_R4_BACKSLASH")),
        ("SEMI", format!("{clean}?q=1;xsec_token=SECRET_R4_SEMI")),
        ("FRAG_SEMI", format!("{clean}#section;xsec_token=SECRET_R4_FRAG_SEMI")),
        ("DOUBLE_KEY", format!("{clean}?%2578sec_token=SECRET_R4_DOUBLE_KEY")),
        ("PAREN", format!("{clean}?foo=(bar)&xsec_token=SECRET_R4_PAREN")),
        ("BOLD", format!("**{clean}?xsec_token=SECRET_R4_BOLD**")),
        ("DOT", format!("Ends with {clean}?xsec_token=SECRET_R4_DOT.")),
    ];
    let mut md_lines: Vec<String> = vectors
        .iter()
        .map(|(name, url)| {
            if *name == "PAREN" {
                format!("- {name}: [PAREN]({url})")
            } else if *name == "BOLD" || *name == "DOT" {
                format!("- {name}: {url}")
            } else {
                format!("- {name}: [{name}]({url})")
            }
        })
        .collect();
    md_lines.push(
        "- LEGAL: https://example.com/post?xsec_token=LEGAL_ENTITY_R4&utm_source=keep&type=note&source=web"
            .to_string(),
    );
    md_lines.push(
        "- PROFILE: https://www.xiaohongshu.com/user/profile/alice?tab=notes&xsec_token=DROP_PROFILE_R4"
            .to_string(),
    );
    md_lines.push(
        "- SEARCH: https://www.xiaohongshu.com/search_result?keyword=cat&type=note&source=web&xsec_token=DROP_SEARCH_R4"
            .to_string(),
    );
    let encode_once = |input: &str| -> String {
        let mut out = String::new();
        for byte in input.bytes() {
            if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
                out.push(byte as char);
            } else {
                out.push_str(&format!("%{:02X}", byte));
            }
        }
        out
    };
    let layer_raw = format!("{clean}?xsec_token=SECRET_R4_LAYER");
    let mut encoded = layer_raw.clone();
    for layers in 1..=8 {
        encoded = encode_once(&encoded);
        md_lines.push(format!("- LAYER_STAND_{layers}: {encoded}"));
        md_lines.push(format!("- LAYER_NEST_{layers}: https://example.com/go?u={encoded}"));
        md_lines.push(format!("- LAYER_PATH_{layers}: https://example.com/redirect/{encoded}"));
    }
    let md = format!("# 边界矩阵\n\n{}\n", md_lines.join("\n"));
    let html_links: Vec<String> = vectors
        .iter()
        .map(|(name, url)| format!(r#"<a href="{url}">{name}</a>"#))
        .collect();
    let html = format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><title>边界矩阵</title></head><body><p>{}</p><p>LEGAL <a href="https://example.com/post?xsec_token=LEGAL_HTML_R4&utm_source=keep&type=note&source=web">legal</a></p></body></html>"#,
        html_links.join(" ")
    );
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/boundary-matrix".to_string(),
            title: "边界矩阵".to_string(),
            site: "example.com".to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: md.clone(),
            html: html.clone(),
            text: md.clone(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let id = report.items[0].clone();
    let item_dir = item_dir_of(&root, &id);

    let content = fs::read_to_string(item_dir.join("files/content.md")).unwrap();
    assert!(!content.contains("SECRET_R4_"), "{content}");
    assert!(content.contains("q=it's"), "{content}");
    assert!(content.contains("q={a}"), "{content}");
    assert!(content.contains("q=1"), "{content}");
    assert!(content.contains("#section"), "{content}");
    assert!(content.contains("foo=(bar)"), "{content}");
    assert!(content.contains(&format!("**{clean}**")), "{content}");
    assert!(content.contains(&format!("Ends with {clean}.")), "{content}");
    assert!(
        content.contains("https://example.com/post?xsec_token=LEGAL_ENTITY_R4&utm_source=keep&type=note&source=web"),
        "{content}"
    );
    assert!(content.contains("tab=notes"), "{content}");
    assert!(content.contains("keyword=cat&type=note&source=web"), "{content}");
    assert!(!content.contains("DROP_PROFILE_R4"));
    assert!(!content.contains("DROP_SEARCH_R4"));

    let snapshot = fs::read_to_string(item_dir.join("files/snapshot.html")).unwrap_or_default();
    assert!(!snapshot.contains("SECRET_R4_"), "{snapshot}");
    assert!(snapshot.contains("LEGAL_HTML_R4"), "{snapshot}");
    assert!(
        snapshot.contains("type=note&source=web") || snapshot.contains("type=note&amp;source=web"),
        "{snapshot}"
    );
    let item_json_text = fs::read_to_string(item_dir.join("item.json")).unwrap();
    assert!(!item_json_text.contains("SECRET_R4_"), "{item_json_text}");

    let quiet_md = lib.export_quiet_markdown(&id, false).unwrap().markdown;
    let quiet_xml = lib.export_quiet_docxml(&id, false).unwrap().xml;
    let article_export = lib
        .article_markdown_for_export(&id, false, "zh-CN")
        .unwrap()
        .unwrap();
    let obsidian = fullfold_core::obsidian_export::render_note(
        &fullfold_core::obsidian_export::ObsidianNote {
            title: "边界矩阵",
            body: &md,
            source_url: Some("https://example.com/boundary-matrix"),
            author: None,
            published_at: None,
            tags: &[],
            added_at: None,
            note: &md,
            cover: None,
            highlights: &[],
            include_highlights: false,
        },
        &[],
        Path::new("."),
        Path::new("attachments"),
    );
    for output in [quiet_md.as_str(), quiet_xml.as_str(), article_export.as_str(), obsidian.as_str()] {
        assert!(!output.contains("SECRET_R4_"), "public output leaked: {output}");
    }

    let frag = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/boundary-fragment".to_string(),
            title: "边界片段".to_string(),
            site: "example.com".to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: format!(
                "# 边界片段\n\n[host](https://www.xiaohongshu.com./explore/{note_id}?xsec_token=SECRET_R4_FRAG_HOST)\n\n[nested](https://example.com/redirect/https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{note_id}%3Fxsec_token%3DSECRET_R4_FRAG_NESTED)\n"
            ),
            html: format!(
                r#"<div style="background:url('https://www.xiaohongshu.com./explore/{note_id}?xsec_token=SECRET_R4_FRAG_STYLE')"><a href="https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{note_id}%3Fxsec_token%3DSECRET_R4_FRAG_HTML">x</a></div>"#
            ),
            text: "片段".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let frag_report = lib.save_capture(&frag, &mut |_| {}).unwrap();
    let frag_dir = item_dir_of(&root, &frag_report.items[0]);
    let frag_md = fs::read_to_string(frag_dir.join("files/content.md")).unwrap();
    let frag_snapshot = fs::read_to_string(frag_dir.join("files/snapshot.html")).unwrap();
    assert!(!frag_md.contains("SECRET_R4_"), "{frag_md}");
    assert!(!frag_snapshot.contains("SECRET_R4_"), "{frag_snapshot}");

    assert_no_prefix_in_tree(&root, "SECRET_R4_");
    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    assert_no_prefix_in_tree(&exported.output_dir, "SECRET_R4_");
    let manifest = fs::read_to_string(exported.output_dir.join("manifest.json")).unwrap();
    assert!(!manifest.contains("SECRET_R4_"));
}

#[test]
fn boundary_round5_public_tree_matrix_scrubs_review5_and_preserves_legit() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let note_id = "6b2a736d000000000902d745";
    let clean = format!("https://www.xiaohongshu.com/explore/{note_id}");
    let vectors: Vec<(&str, String)> = vec![
        (
            "LT_ENTITY",
            format!("{clean}?q=&lt;x&gt;&xsec_token=SECRET_R5_LT_ENTITY"),
        ),
        (
            "LT_DEC",
            format!("{clean}?q=&#60;x&#62;&xsec_token=SECRET_R5_LT_DEC"),
        ),
        (
            "LT_HEX",
            format!("{clean}?q=&#x3c;x&#x3e;&xsec_token=SECRET_R5_LT_HEX"),
        ),
        (
            "PATH_PROTO_ENC",
            format!(
                "https://example.com/redirect/%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{note_id}%3Fxsec_token%3DSECRET_R5_PATH_PROTO"
            ),
        ),
        (
            "PATH_ALL_ENC",
            format!(
                "https://example.com/redirect/%68%74%74%70%73%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{note_id}%3Fxsec_token%3DSECRET_R5_PATH_ALL"
            ),
        ),
        (
            "JSON_UNI",
            format!(
                r"https\u003a\u002f\u002fwww.xiaohongshu.com\u002fexplore\u002f{note_id}\u003fxsec_token\u003dSECRET_R5_JSON_UNI"
            ),
        ),
        (
            "CSS_ESC",
            format!(
                r"https\3a \2f \2f www.xiaohongshu.com/explore/{note_id}\3f xsec_token=SECRET_R5_CSS_ESC"
            ),
        ),
    ];
    let mut md_lines: Vec<String> = vectors
        .iter()
        .map(|(name, url)| format!("- {name}: {url}"))
        .collect();
    let keep_lines = [
        "- KEEP_SUBSTRING: https://example.com/search?q=xiaohongshu.com&utm_source=keep_sub&xsec_token=KEEP_SUB",
        "- KEEP_IDN: https://例子.com/page?utm_source=keep_idn&xsec_token=KEEP_IDN&tab=notes",
        "- KEEP_PUNY: https://xn--bcher-kva.example/page?utm_source=keep_puny&xsec_token=KEEP_PUNY",
        "- KEEP_IPV6: https://[::1]/page?xsec_token=KEEP_IPV6&utm_source=keep_v6",
        "- KEEP_XHS_TYPE_SOURCE: https://www.xiaohongshu.com/search_result?keyword=cat&type=note&source=web",
        "- KEEP_PROFILE: https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?tab=notes",
    ];
    for line in keep_lines {
        md_lines.push(line.to_string());
    }
    md_lines.push(format!(
        "- KEEP_NESTED_OUTER: https://example.com/go?u={clean}?xsec_token=SECRET_R5_NESTED&utm_source=keep_outer"
    ));
    let md = format!("# 第五轮边界矩阵\n\n{}\n", md_lines.join("\n"));
    let html = format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><style>.x{{background:url("{clean}?q=&lt;x&gt;&xsec_token=SECRET_R5_CSS_HTML")}}</style></head><body><pre>{}</pre><a href="{clean}?q=&#60;x&#62;&xsec_token=SECRET_R5_HTML_DEC">dec</a></body></html>"#,
        md_lines.join("\n")
    );
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/review5-matrix".to_string(),
            title: "第五轮边界矩阵".to_string(),
            site: "example.com".to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: md.clone(),
            html: html.clone(),
            text: md.clone(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let id = report.items[0].clone();
    let item_dir = item_dir_of(&root, &id);

    let content = fs::read_to_string(item_dir.join("files/content.md")).unwrap();
    assert!(!content.contains("SECRET_R5_"), "{content}");
    if !content.trim().is_empty() {
        for line in keep_lines {
            assert!(content.contains(line), "合法行被改写: {line}\n{content}");
        }
        assert!(content.contains("utm_source=keep_outer"), "{content}");
        assert!(content.contains(&clean), "{content}");
        assert!(
            content.contains(&format!(
                "https://example.com/redirect/%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{note_id}"
            )),
            "{content}"
        );
        assert!(
            content.contains(&format!(
                "https://example.com/redirect/%68%74%74%70%73%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{note_id}"
            )),
            "{content}"
        );
    }
    let snapshot = fs::read_to_string(item_dir.join("files/snapshot.html")).unwrap_or_default();
    assert!(!snapshot.contains("SECRET_R5_"), "{snapshot}");
    if !content.trim().is_empty() {
        assert!(snapshot.contains("KEEP_SUBSTRING"), "{snapshot}");
    }

    let note = format!(
        "备注 {}\n{}",
        vectors[0].1,
        vectors.iter().map(|(_, url)| url.clone()).collect::<Vec<_>>().join("\n")
    );
    let patched = lib
        .patch(
            &id,
            &Patch {
                note: Some(note.clone()),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(!patched.note.contains("SECRET_R5_"), "{}", patched.note);
    let item_json = fs::read_to_string(item_dir.join("item.json")).unwrap();
    assert!(!item_json.contains("SECRET_R5_"), "{item_json}");
    assert!(!item_json.to_lowercase().contains("secret_r5_"));

    let quiet_md = lib.export_quiet_markdown(&id, false).unwrap().markdown;
    let quiet_xml = lib.export_quiet_docxml(&id, false).unwrap().xml;
    let article_export = lib
        .article_markdown_for_export(&id, false, "zh-CN")
        .unwrap()
        .unwrap();
    let obsidian = fullfold_core::obsidian_export::render_note(
        &fullfold_core::obsidian_export::ObsidianNote {
            title: "第五轮边界矩阵",
            body: &md,
            source_url: Some("https://example.com/review5-matrix"),
            author: None,
            published_at: None,
            tags: &[],
            added_at: None,
            note: &note,
            cover: None,
            highlights: &[],
            include_highlights: false,
        },
        &[],
        Path::new("."),
        Path::new("attachments"),
    );
    for output in [
        quiet_md.as_str(),
        quiet_xml.as_str(),
        article_export.as_str(),
        obsidian.as_str(),
    ] {
        assert!(!output.contains("SECRET_R5_"), "public output leaked: {output}");
    }
    assert_no_prefix_in_tree(&root, "SECRET_R5_");
    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    assert_no_prefix_in_tree(&exported.output_dir, "SECRET_R5_");
    let manifest = fs::read_to_string(exported.output_dir.join("manifest.json")).unwrap();
    assert!(!manifest.contains("SECRET_R5_"));
}

#[test]
fn export_copy_preserves_binary_and_non_utf8_losslessly() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/binary-export".to_string(),
            title: "二进制导出".to_string(),
            site: "example.com".to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: "# 二进制导出\n\n正文".to_string(),
            html: "<p>正文</p>".to_string(),
            text: "正文".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    let item_dir = item_dir_of(&root, &id);
    let files_dir = item_dir.join("files");
    fs::create_dir_all(&files_dir).unwrap();
    let note_id = "6b2a736d000000000902d745";
    let clean = format!("https://www.xiaohongshu.com/explore/{note_id}");
    let dirty_url = format!("{clean}?xsec_token=SECRET_R5_BIN");
    let removed = format!("?xsec_token=SECRET_R5_BIN").len();

    let png_prefix = [0x89u8, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut custom = Vec::new();
    custom.extend_from_slice(&png_prefix);
    custom.extend_from_slice(b"prefix ");
    custom.extend_from_slice(dirty_url.as_bytes());
    custom.extend_from_slice(&[0x80, 0x81, 0xFE, 0xFF]);
    custom.extend_from_slice(b" suffix");
    let custom_path = files_dir.join("photo-custom.bin");
    fs::write(&custom_path, &custom).unwrap();

    let clean_binary: Vec<u8> = vec![
        0x89, 0x50, 0x4E, 0x47, 0x00, 0xFF, 0xFE, 0x80, 0x81, 0x00, 0x01, 0x02, 0x03,
    ];
    let clean_path = files_dir.join("photo-clean.bin");
    fs::write(&clean_path, &clean_binary).unwrap();

    let gbk = [0xD6u8, 0xD0, 0xCE, 0xC4];
    let mut gbk_file = Vec::new();
    gbk_file.extend_from_slice(&gbk);
    gbk_file.extend_from_slice(b" ");
    gbk_file.extend_from_slice(dirty_url.as_bytes());
    gbk_file.extend_from_slice(b" ");
    gbk_file.extend_from_slice(&gbk);
    let gbk_path = files_dir.join("notes-gbk.txt");
    fs::write(&gbk_path, &gbk_file).unwrap();

    let mut nul_file = Vec::new();
    nul_file.extend_from_slice(b"\x00head\x00 ");
    nul_file.extend_from_slice(dirty_url.as_bytes());
    nul_file.extend_from_slice(b" \x00tail\x00");
    let nul_path = files_dir.join("with-nul.txt");
    fs::write(&nul_path, &nul_file).unwrap();

    let mut large = vec![0u8; 8 * 1024 * 1024 + 256];
    let insert_at = 1024usize;
    let dirty_bytes = dirty_url.as_bytes();
    large[insert_at..insert_at + dirty_bytes.len()].copy_from_slice(dirty_bytes);
    let large_path = files_dir.join("large.bin");
    fs::write(&large_path, &large).unwrap();

    let custom_before = fs::read(&custom_path).unwrap();
    let clean_before = fs::read(&clean_path).unwrap();
    let gbk_before = fs::read(&gbk_path).unwrap();
    let nul_before = fs::read(&nul_path).unwrap();
    let large_before = fs::read(&large_path).unwrap();

    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    let rel = item_dir
        .strip_prefix(&root)
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/");
    let exported_files = exported.output_dir.join("library").join(&rel).join("files");

    let mut expected_custom = Vec::new();
    expected_custom.extend_from_slice(&png_prefix);
    expected_custom.extend_from_slice(b"prefix ");
    expected_custom.extend_from_slice(clean.as_bytes());
    expected_custom.extend_from_slice(&[0x80, 0x81, 0xFE, 0xFF]);
    expected_custom.extend_from_slice(b" suffix");
    let out_custom = fs::read(exported_files.join("photo-custom.bin")).unwrap();
    assert_eq!(out_custom, expected_custom);
    assert!(!out_custom.windows(3).any(|window| window == [0xEF, 0xBF, 0xBD]));
    assert_eq!(out_custom.len(), custom.len() - removed);

    let out_clean = fs::read(exported_files.join("photo-clean.bin")).unwrap();
    assert_eq!(out_clean, clean_binary, "clean binary 必须逐字节一致");

    let mut expected_gbk = Vec::new();
    expected_gbk.extend_from_slice(&gbk);
    expected_gbk.extend_from_slice(b" ");
    expected_gbk.extend_from_slice(clean.as_bytes());
    expected_gbk.extend_from_slice(b" ");
    expected_gbk.extend_from_slice(&gbk);
    let out_gbk = fs::read(exported_files.join("notes-gbk.txt")).unwrap();
    assert_eq!(out_gbk, expected_gbk, "GBK 非 UTF-8 文本必须字节级无损");
    assert!(!out_gbk.windows(3).any(|window| window == [0xEF, 0xBF, 0xBD]));

    let mut expected_nul = Vec::new();
    expected_nul.extend_from_slice(b"\x00head\x00 ");
    expected_nul.extend_from_slice(clean.as_bytes());
    expected_nul.extend_from_slice(b" \x00tail\x00");
    let out_nul = fs::read(exported_files.join("with-nul.txt")).unwrap();
    assert_eq!(out_nul, expected_nul, "NUL 文本必须保留 NUL 且仅删敏感参数");

    let out_large = fs::read(exported_files.join("large.bin")).unwrap();
    assert_eq!(out_large.len(), large.len() - removed);
    assert_eq!(&out_large[..insert_at], &large[..insert_at]);
    assert_eq!(
        &out_large[insert_at..insert_at + clean.len()],
        clean.as_bytes()
    );
    let tail_start = insert_at + dirty_bytes.len();
    assert_eq!(
        &out_large[insert_at + clean.len()..],
        &large[tail_start..],
        "大二进制除被删 token 参数外必须原字节保留"
    );

    assert_eq!(fs::read(&custom_path).unwrap(), custom_before);
    assert_eq!(fs::read(&clean_path).unwrap(), clean_before);
    assert_eq!(fs::read(&gbk_path).unwrap(), gbk_before);
    assert_eq!(fs::read(&nul_path).unwrap(), nul_before);
    assert_eq!(fs::read(&large_path).unwrap(), large_before);
    assert_no_prefix_in_tree(&exported.output_dir, "SECRET_R5_BIN");
}

#[test]
fn boundary_round6_public_tree_matrix_scrubs_review6_and_preserves_legit() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let note_id = "6b2a736d000000000902d745";
    let clean = format!("https://www.xiaohongshu.com/explore/{note_id}");
    let a = r"- A: https:\3A \2F \2F example.com/x";
    let b = format!(
        "- B: https://example.com/redirect/{clean}?xsec_token=SECRET_R6_ESC&utm_source=outer_keep"
    );
    let md = format!(
        "# 第六轮边界\n\n\
         - SEMI: https://example.com/go?u={clean}%3Bxsec_token%3DSECRET_R6_SEMI\n\
         - SEMI2: https://example.com/go?u={clean}%253Bxsec_token%253DSECRET_R6_SEMI2\n\
         - BARE: www.xiaohongshu.com/explore/{note_id}?xsec_token=SECRET_R6_BARE\n\
         - BARE_SUB: m.xiaohongshu.com/explore/{note_id}?xsec_token=SECRET_R6_BARE_SUB\n\
         - PROTO_ENC: %2F%2Fwww.xiaohongshu.com%2Fexplore%2F{note_id}%3Fxsec_token%3DSECRET_R6_PROTO\n\
         - H: %68ttps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{note_id}%3Fxsec_token%3DSECRET_R6_H\n\
         - NESTED_X: https://example.com/redirect/{clean}?xsec_token=SECRET_R6_X&xsec_token=KEEP_R6_X?x\n\
         - ENTITY: {clean}?q=&LT;x&GT;&xsec_token=SECRET_R6_ENT\n\
         - NONXHS: https\\u003a\\u002f\\u002fexample.com\\u002fpath?xsec_token=KEEP_R6_JSON\n\
         {a}\n{b}\n\
         - CLEAN: https://example.com/redirect/{clean}?utm_source=outer_keep\n"
    );
    let html = format!(
        "<!doctype html><html><body><p>正文保留</p>\
         <a href=\"{clean}%253Bxsec_token%253DSECRET_R6_HTML_SEMI\">s</a>\
         <a href=\"www.xiaohongshu.com/explore/{note_id}?xsec_token=SECRET_R6_HTML_BARE\">b</a>\
         <a href=\"%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{note_id}%3Fxsec_token%3DSECRET_R6_HTML_PROTO\">p</a>\
         <span>{clean}?q=&LT;x&GT;&xsec_token=SECRET_R6_HTML_ENT</span>\
         </body></html>"
    );
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/boundary-r6".to_string(),
            title: "第六轮边界".to_string(),
            site: "example.com".to_string(),
            excerpt: Some(format!("{clean}?xsec_token=SECRET_R6_NOTE")),
            ..Default::default()
        },
        note: format!("备注 {clean}?xsec_token=SECRET_R6_NOTE outer utm_source=outer_keep"),
        article: Some(CaptureArticle {
            markdown: md.clone(),
            html: html.clone(),
            text: md.clone(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let id = report.items[0].clone();
    let item_dir = item_dir_of(&root, &id);
    let content = fs::read_to_string(item_dir.join("files/content.md")).unwrap();
    assert!(!content.contains("SECRET_R6_"), "{content}");
    if !content.trim().is_empty() {
        assert!(content.contains("utm_source=outer_keep"), "{content}");
        assert!(
            content.contains(&format!("- NESTED_X: https://example.com/redirect/{clean}")),
            "{content}"
        );
        assert!(content.contains("KEEP_R6_JSON"), "{content}");
        assert!(content.contains("&LT;x&GT;"), "{content}");
    }
    let snapshot = fs::read_to_string(item_dir.join("files/snapshot.html")).unwrap_or_default();
    assert!(!snapshot.contains("SECRET_R6_"), "{snapshot}");
    if !content.trim().is_empty() {
        assert!(snapshot.contains("正文保留"), "{snapshot}");
    }
    let item_json_text = fs::read_to_string(item_dir.join("item.json")).unwrap();
    assert!(!item_json_text.contains("SECRET_R6_"), "{item_json_text}");
    assert!(!lib.item(&id).unwrap().note.contains("SECRET_R6_"));
    let quiet_md = lib.export_quiet_markdown(&id, false).unwrap().markdown;
    let quiet_xml = lib.export_quiet_docxml(&id, false).unwrap().xml;
    let article_export = lib
        .article_markdown_for_export(&id, false, "zh-CN")
        .unwrap()
        .unwrap();
    let obsidian = fullfold_core::obsidian_export::render_note(
        &fullfold_core::obsidian_export::ObsidianNote {
            title: "第六轮边界",
            body: &content,
            source_url: Some("https://example.com/boundary-r6"),
            author: None,
            published_at: None,
            tags: &[],
            added_at: None,
            note: &content,
            cover: None,
            highlights: &[],
            include_highlights: false,
        },
        &[],
        Path::new("."),
        Path::new("attachments"),
    );
    for output in [quiet_md.as_str(), quiet_xml.as_str(), article_export.as_str(), obsidian.as_str()] {
        assert!(!output.contains("SECRET_R6_"), "public output leaked: {output}");
    }
    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    fn walk(root: &Path) -> Vec<std::path::PathBuf> {
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(path) = stack.pop() {
            if path.is_dir() {
                for entry in fs::read_dir(&path).unwrap().flatten() {
                    stack.push(entry.path());
                }
            } else if path.is_file() {
                out.push(path);
            }
        }
        out
    }
    for path in walk(&exported.output_dir) {
        let bytes = fs::read(&path).unwrap();
        assert!(
            !bytes.windows(b"SECRET_R6_".len()).any(|w| w == b"SECRET_R6_"),
            "export leaked in {}",
            path.display()
        );
    }
    let snap_raw = format!(
        "<p>{clean}?q=&LT;x&GT;&xsec_token=SECRET_R6_SNAP</p><p>%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{note_id}%3Fxsec_token%3DSECRET_R6_SNAP2</p>"
    );
    let snap_clean = fullfold_core::sanitize_public_snapshot_html(&snap_raw);
    assert!(!snap_clean.contains("SECRET_R6_SNAP"), "{snap_clean}");
    assert!(snap_clean.contains("&LT;x&GT;"), "{snap_clean}");
}

#[test]
fn export_copy_scrubs_review6_nested_encoded_binary_and_malformed_utf16_losslessly() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/bin-r6".to_string(),
            title: "二进制边界".to_string(),
            site: "example.com".to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: "# 二进制边界\n\n正文".to_string(),
            html: "<p>正文</p>".to_string(),
            text: "正文".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    let item_dir = item_dir_of(&root, &id);
    fs::create_dir_all(item_dir.join("versions")).unwrap();
    let note_id = "6b2a736d000000000902d745";
    let clean = format!("https://www.xiaohongshu.com/explore/{note_id}");
    let files = item_dir.join("files");

    let b2_in = format!(
        "pre{}{} https://example.com/go?u={clean}?xsec_token=SECRET_R6_BIN_NESTED {}post",
        '\0', "", '\0'
    );
    fs::write(files.join("b2.bin"), b2_in.as_bytes()).unwrap();
    let b2_expected = format!("pre{} https://example.com/go?u={clean} {}post", '\0', '\0');
    let b3_in = format!(
        "pre{} https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{note_id}%3Fxsec_token%3DSECRET_R6_BIN_PCT {}post",
        '\0', '\0'
    );
    fs::write(files.join("b3.bin"), b3_in.as_bytes()).unwrap();
    let b3_expected = format!(
        "pre{} https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{note_id} {}post",
        '\0', '\0'
    );
    let b4_in = format!(
        "pre{} https\\u003a\\u002f\\u002fwww.xiaohongshu.com\\u002fexplore\\u002f{note_id}\\u003fxsec_token\\u003dSECRET_R6_BIN_JSON {}post",
        '\0', '\0'
    );
    fs::write(files.join("b4.bin"), b4_in.as_bytes()).unwrap();
    let b5_in = format!("\0head {clean}?q=1&xsec_token=SECRET_R6_BIN_DIRECT \0tail");
    fs::write(files.join("b5.txt"), b5_in.as_bytes()).unwrap();
    let b5_expected = format!("\0head {clean}?q=1 \0tail");
    let gbk = [0xD6u8, 0xD0, 0xCE, 0xC4];
    let mut b9_in = Vec::new();
    b9_in.extend_from_slice(&gbk);
    b9_in.extend_from_slice(b" ");
    b9_in.extend_from_slice(format!("https://example.com/go?u={clean}?xsec_token=SECRET_R6_BIN_GBK").as_bytes());
    b9_in.extend_from_slice(b" ");
    b9_in.extend_from_slice(&gbk);
    fs::write(files.join("b9.txt"), &b9_in).unwrap();
    let mut b9_expected = Vec::new();
    b9_expected.extend_from_slice(&gbk);
    b9_expected.extend_from_slice(b" ");
    b9_expected.extend_from_slice(format!("https://example.com/go?u={clean}").as_bytes());
    b9_expected.extend_from_slice(b" ");
    b9_expected.extend_from_slice(&gbk);

    let v6_text = format!("中文保留 {clean}?xsec_token=SECRET_R6_UTF16_OK\n");
    let mut v6 = vec![0xFFu8, 0xFE];
    for unit in v6_text.encode_utf16() {
        v6.extend_from_slice(&unit.to_le_bytes());
    }
    fs::write(item_dir.join("versions/v6.md"), &v6).unwrap();
    let v7_text = format!("odd {clean}?xsec_token=SECRET_R6_UTF16_ODD\n");
    let mut v7 = vec![0xFFu8, 0xFE];
    for unit in v7_text.encode_utf16() {
        v7.extend_from_slice(&unit.to_le_bytes());
    }
    v7.push(0x41);
    fs::write(item_dir.join("versions/v7.md"), &v7).unwrap();
    let mut v8 = vec![0xFFu8, 0xFE];
    v8.extend_from_slice(&0xD800u16.to_le_bytes());
    for unit in format!(" {clean}?xsec_token=SECRET_R6_UTF16_SURR\n").encode_utf16() {
        v8.extend_from_slice(&unit.to_le_bytes());
    }
    fs::write(item_dir.join("versions/v8.md"), &v8).unwrap();

    let tracked = [
        "files/b2.bin", "files/b3.bin", "files/b4.bin", "files/b5.txt",
        "files/b9.txt", "versions/v6.md", "versions/v7.md", "versions/v8.md",
    ];
    let before: Vec<Vec<u8>> = tracked
        .iter()
        .map(|rel| fs::read(item_dir.join(rel)).unwrap())
        .collect();
    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    let out_item = exported
        .output_dir
        .join("library")
        .join(item_dir.strip_prefix(&root).unwrap());
    assert_eq!(fs::read(out_item.join("files/b2.bin")).unwrap(), b2_expected.as_bytes());
    assert_eq!(fs::read(out_item.join("files/b3.bin")).unwrap(), b3_expected.as_bytes());
    assert_eq!(fs::read(out_item.join("files/b5.txt")).unwrap(), b5_expected.as_bytes());
    assert_eq!(fs::read(out_item.join("files/b9.txt")).unwrap(), b9_expected);
    let b4 = fs::read(out_item.join("files/b4.bin")).unwrap();
    assert!(!b4.windows(b"SECRET_R6_BIN_JSON".len()).any(|w| w == b"SECRET_R6_BIN_JSON"));
    assert!(b4.starts_with(b"pre"));
    assert!(b4.ends_with(b"post"));
    for rel in ["files/b2.bin", "files/b3.bin", "files/b4.bin", "files/b9.txt"] {
        let bytes = fs::read(out_item.join(rel)).unwrap();
        assert!(!bytes.windows(3).any(|w| w == [0xEF, 0xBF, 0xBD]), "no replacement in {rel}");
    }
    let out_v6 = fs::read(out_item.join("versions/v6.md")).unwrap();
    assert!(out_v6.starts_with(&[0xFF, 0xFE]));
    let v6_units: Vec<u16> = out_v6[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    let v6_decoded = String::from_utf16_lossy(&v6_units);
    assert!(!v6_decoded.contains("SECRET_R6_UTF16_OK"));
    assert!(v6_decoded.contains("中文保留"));
    let out_v7 = fs::read(out_item.join("versions/v7.md")).unwrap();
    let needle7: Vec<u8> = "SECRET_R6_UTF16_ODD".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    assert!(!out_v7.windows(needle7.len()).any(|w| w == needle7));
    assert!(out_v7.starts_with(&[0xFF, 0xFE]));
    assert_eq!(out_v7.last().copied(), Some(0x41));
    assert!(out_v7.len() < v7.len());
    let out_v8 = fs::read(out_item.join("versions/v8.md")).unwrap();
    let needle8: Vec<u8> = "SECRET_R6_UTF16_SURR".encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    assert!(!out_v8.windows(needle8.len()).any(|w| w == needle8));
    assert!(out_v8.starts_with(&[0xFF, 0xFE, 0x00, 0xD8]));
    assert!(out_v8.len() < v8.len());
    for (rel, original) in tracked.iter().zip(before.iter()) {
        assert_eq!(&fs::read(item_dir.join(rel)).unwrap(), original, "local bytes changed {rel}");
    }
    fn walk(root: &Path) -> Vec<std::path::PathBuf> {
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(path) = stack.pop() {
            if path.is_dir() {
                for entry in fs::read_dir(&path).unwrap().flatten() {
                    stack.push(entry.path());
                }
            } else if path.is_file() {
                out.push(path);
            }
        }
        out
    }
    for secret in [
        "SECRET_R6_BIN_NESTED", "SECRET_R6_BIN_PCT", "SECRET_R6_BIN_JSON",
        "SECRET_R6_BIN_DIRECT", "SECRET_R6_BIN_GBK", "SECRET_R6_UTF16_OK",
        "SECRET_R6_UTF16_ODD", "SECRET_R6_UTF16_SURR",
    ] {
        let ascii = secret.as_bytes();
        let utf16le: Vec<u8> = secret.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
        let utf16be: Vec<u8> = secret.encode_utf16().flat_map(|u| u.to_be_bytes()).collect();
        for path in walk(&exported.output_dir) {
            let bytes = fs::read(&path).unwrap();
            assert!(
                !bytes.windows(ascii.len()).any(|w| w == ascii)
                    && !bytes.windows(utf16le.len()).any(|w| w == utf16le)
                    && !bytes.windows(utf16be.len()).any(|w| w == utf16be),
                "{secret} leaked in {}",
                path.display()
            );
        }
    }
}

#[test]
fn boundary_round7_public_tree_matrix_scrubs_review7_and_preserves_entities() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let note_id = "6b2a736d000000000902d745";
    let clean = format!("https://www.xiaohongshu.com/explore/{note_id}");
    let a = r"- A: https:\3A \2F \2F example.com/x";
    let b = format!(
        "- B: https://example.com/redirect/{clean}?xsec_token=SECRET_R7_ESC&utm_source=outer_keep"
    );
    let md = format!(
        "# 第七轮边界\n\n\
         - ESC_LATE_JSON: {clean}/some/very/long/path\\u003fxsec_token\\u003dSECRET_R7_ELJ\n\
         - ESC_LATE_CSS: {clean}/some/very/long/path\\3F xsec_token=SECRET_R7_ELC\n\
         - ESC_CSS_KEY: {clean}?xsec_token\\3D SECRET_R7_CSSKEY\n\
         - MULTI_XSEC: https://example.com/redirect/{clean}?xsec_token=SECRET_R7_M1&xsec_token=SECRET_R7_M2\n\
         - MULTI_SRC: https://example.com/redirect/{clean}?xsec_token=SECRET_R7_MS1&xsec_source=SECRET_R7_MS2&foo=1&xsec_token=SECRET_R7_MS3?x\n\
         - FIRST_SUFFIX: https://example.com/redirect/{clean}?xsec_token=SECRET_R7_S?x&foo=1\n\
         - BARE_DOT: www.xiaohongshu.com./explore/{note_id}?xsec_token=SECRET_R7_BD\n\
         - BARE_PORT: www.xiaohongshu.com:443/explore/{note_id}?xsec_token=SECRET_R7_BP\n\
         - BARE_DOT_PORT: www.xiaohongshu.com.:443/explore/{note_id}?xsec_token=SECRET_R7_BDP\n\
         - BARE_ENC_ALL: %77ww.xiaohongshu.com%2Fexplore%2F{note_id}%3Fxsec_token%3DSECRET_R7_BE\n\
         - BARE_ENC_DOTS: www%2Exiaohongshu%2Ecom%2Fexplore%2F{note_id}%3Fxsec_token%3DSECRET_R7_BED\n\
         - MIXED_SCHEME: h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{note_id}%3Fxsec_token%3DSECRET_R7_MHT\n\
         - MIXED_SCHEME2: ht%74ps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{note_id}%3Fxsec_token%3DSECRET_R7_MHT2\n\
         - ONE_SLASH: %2Fwww.xiaohongshu.com%2Fexplore%2F{note_id}%3Fxsec_token%3DSECRET_R7_OS\n\
         - LIT_ONE_SLASH: https:/www.xiaohongshu.com/explore/{note_id}?xsec_token=SECRET_R7_LOS\n\
         - ENTITY_ONLY: {clean}?xsec_token=SECRET_R7_EO&q=&#60;\n\
         - ENTITY_MIX: {clean}?q=&#60;a&lt;b&xsec_token=SECRET_R7_EM\n\
         - ENTITY_AMP: {clean}?foo=1&amp;bar=2&amp;xsec_token=SECRET_R7_AMP\n\
         - SCHEME_ENTITY: https&#58;//www.xiaohongshu.com/explore/{note_id}?xsec_token=SECRET_R7_SE\n\
         - KEEP: https://example.com/post?xsec_token=KEEP_R7&utm_source=keep&type=note&source=web\n\
         {a}\n{b}\n"
    );
    let html = format!(
        "<!doctype html><html><body><p>正文保留</p>\
         <a href=\"{clean}?xsec_token=SECRET_R7_HTML&q=&#60;\">e</a>\
         <a href=\"www.xiaohongshu.com:443/explore/{note_id}?xsec_token=SECRET_R7_HTML_BP\">bp</a>\
         </body></html>"
    );
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/boundary-r7".to_string(),
            title: "第七轮边界".to_string(),
            site: "example.com".to_string(),
            excerpt: Some(format!("{clean}?xsec_token=SECRET_R7_NOTE")),
            ..Default::default()
        },
        note: format!("备注 {clean}?xsec_token=SECRET_R7_NOTE &q=&#60; outer utm_source=outer_keep"),
        article: Some(CaptureArticle {
            markdown: md.clone(),
            html: html.clone(),
            text: md.clone(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let id = report.items[0].clone();
    let item_dir = item_dir_of(&root, &id);
    let content = fs::read_to_string(item_dir.join("files/content.md")).unwrap();
    assert!(!content.contains("SECRET_R7_"), "{content}");
    for expected in [
        format!("- ESC_LATE_JSON: {clean}/some/very/long/path"),
        format!("- ESC_LATE_CSS: {clean}/some/very/long/path"),
        format!("- ESC_CSS_KEY: {clean}"),
        format!("- MULTI_XSEC: https://example.com/redirect/{clean}"),
        format!("- MULTI_SRC: https://example.com/redirect/{clean}?foo=1"),
        format!("- FIRST_SUFFIX: https://example.com/redirect/{clean}?foo=1"),
        format!("- BARE_DOT: www.xiaohongshu.com./explore/{note_id}"),
        format!("- BARE_PORT: www.xiaohongshu.com:443/explore/{note_id}"),
        format!("- BARE_DOT_PORT: www.xiaohongshu.com.:443/explore/{note_id}"),
        format!("- BARE_ENC_ALL: %77ww.xiaohongshu.com%2Fexplore%2F{note_id}"),
        format!("- BARE_ENC_DOTS: www%2Exiaohongshu%2Ecom%2Fexplore%2F{note_id}"),
        format!("- MIXED_SCHEME: h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{note_id}"),
        format!("- MIXED_SCHEME2: ht%74ps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{note_id}"),
        format!("- ONE_SLASH: %2Fwww.xiaohongshu.com%2Fexplore%2F{note_id}"),
        format!("- LIT_ONE_SLASH: https:/www.xiaohongshu.com/explore/{note_id}"),
        format!("- ENTITY_ONLY: {clean}?q=&#60;"),
        format!("- ENTITY_MIX: {clean}?q=&#60;a&lt;b"),
        format!("- ENTITY_AMP: {clean}?foo=1&amp;bar=2"),
        format!("- SCHEME_ENTITY: https&#58;//www.xiaohongshu.com/explore/{note_id}"),
        format!("- B: https://example.com/redirect/{clean}?utm_source=outer_keep"),
        "KEEP: https://example.com/post?xsec_token=KEEP_R7&utm_source=keep&type=note&source=web".to_string(),
    ] {
        assert!(content.contains(&expected), "missing: {expected}\n{content}");
    }
    assert!(content.contains(a), "{content}");
    let snapshot = fs::read_to_string(item_dir.join("files/snapshot.html")).unwrap_or_default();
    assert!(!snapshot.contains("SECRET_R7_"), "{snapshot}");
    assert!(snapshot.contains("正文保留"), "{snapshot}");
    let item_json_text = fs::read_to_string(item_dir.join("item.json")).unwrap();
    assert!(!item_json_text.contains("SECRET_R7_"), "{item_json_text}");
    let quiet_md = lib.export_quiet_markdown(&id, false).unwrap().markdown;
    let quiet_xml = lib.export_quiet_docxml(&id, false).unwrap().xml;
    let article_export = lib.article_markdown_for_export(&id, false, "zh-CN").unwrap().unwrap();
    for output in [quiet_md.as_str(), quiet_xml.as_str(), article_export.as_str()] {
        assert!(!output.contains("SECRET_R7_"), "public output leaked: {output}");
    }
    let legacy_multi = item_dir.join("files/legacy-multi.txt");
    fs::write(
        &legacy_multi,
        format!("https://example.com/redirect/{clean}?xsec_token=SECRET_R7_M1&xsec_token=SECRET_R7_M2\n"),
    )
    .unwrap();
    let legacy_suffix = item_dir.join("files/legacy-suffix.txt");
    fs::write(
        &legacy_suffix,
        format!("https://example.com/redirect/{clean}?xsec_token=SECRET_R7_M3?x&foo=1\n"),
    )
    .unwrap();
    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    fn walk(root: &Path) -> Vec<std::path::PathBuf> {
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(path) = stack.pop() {
            if path.is_dir() {
                for entry in fs::read_dir(&path).unwrap().flatten() {
                    stack.push(entry.path());
                }
            } else if path.is_file() {
                out.push(path);
            }
        }
        out
    }
    for path in walk(&exported.output_dir) {
        let bytes = fs::read(&path).unwrap();
        assert!(
            !bytes.windows(b"SECRET_R7_".len()).any(|w| w == b"SECRET_R7_"),
            "export leaked in {}",
            path.display()
        );
    }
    let rel = item_dir.strip_prefix(&root).unwrap();
    let out_legacy_multi = fs::read_to_string(
        exported.output_dir.join("library").join(rel).join("files/legacy-multi.txt"),
    )
    .unwrap();
    assert_eq!(
        out_legacy_multi,
        format!("https://example.com/redirect/{clean}\n")
    );
    let out_legacy_suffix = fs::read_to_string(
        exported.output_dir.join("library").join(rel).join("files/legacy-suffix.txt"),
    )
    .unwrap();
    assert_eq!(
        out_legacy_suffix,
        format!("https://example.com/redirect/{clean}?foo=1\n")
    );
    let legacy_local_multi = fs::read_to_string(&legacy_multi).unwrap();
    assert!(legacy_local_multi.contains("SECRET_R7_M2"), "local legacy file must stay untouched");
}

#[test]
fn export_copy_scrubs_review7_entity_binary_and_malformed_utf16_without_rewriting_entities() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/bin-r7".to_string(),
            title: "实体二进制".to_string(),
            site: "example.com".to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: "# 实体二进制\n\n正文".to_string(),
            html: "<p>正文</p>".to_string(),
            text: "正文".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    let item_dir = item_dir_of(&root, &id);
    fs::create_dir_all(item_dir.join("files")).unwrap();
    fs::create_dir_all(item_dir.join("versions")).unwrap();
    let note_id = "6b2a736d000000000902d745";
    let clean = format!("https://www.xiaohongshu.com/explore/{note_id}");
    let files = item_dir.join("files");
    let versions = item_dir.join("versions");
    let mut cases: Vec<(String, Vec<u8>, Vec<u8>)> = Vec::new();
    let mut add_bin = |name: &str, input: Vec<u8>, expected: Vec<u8>| {
        fs::write(files.join(format!("{name}.bin")), &input).unwrap();
        cases.push((name.to_string(), input, expected));
    };
    let with_prefix = |body: String| {
        let mut v = vec![0x80u8];
        v.extend_from_slice(body.as_bytes());
        v
    };
    add_bin(
        "bin_entity_after",
        with_prefix(format!("pre {clean}?xsec_token=SECRET_R7_BD&q=&#60; post")),
        with_prefix(format!("pre {clean}?q=&#60; post")),
    );
    add_bin(
        "bin_entity_two_lt",
        with_prefix(format!("pre {clean}?q=&lt;a&#60;b&xsec_token=SECRET_R7_BE post")),
        with_prefix(format!("pre {clean}?q=&lt;a&#60;b post")),
    );
    add_bin(
        "bin_entity_upper",
        with_prefix(format!("pre {clean}?q=&LT;a&GT;&xsec_token=SECRET_R7_BF post")),
        with_prefix(format!("pre {clean}?q=&LT;a&GT; post")),
    );
    add_bin(
        "bin_entity_mix",
        with_prefix(format!("pre {clean}?q=&#60;a&lt;b&xsec_token=SECRET_R7_BG post")),
        with_prefix(format!("pre {clean}?q=&#60;a&lt;b post")),
    );
    add_bin(
        "bin_suffix_token",
        with_prefix(format!("pre {clean}?xsec_token=SECRET_R7_S?x&foo=1 post")),
        with_prefix(format!("pre {clean}?foo=1 post")),
    );
    let utf16le = |body: &str| -> Vec<u8> {
        let mut out = vec![0xFFu8, 0xFE];
        for unit in body.encode_utf16() {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        out
    };
    let v6 = utf16le(&format!("旧 {clean}?xsec_token=SECRET_R7_V6&x=1 中"));
    let v6_exp = utf16le(&format!("旧 {clean}?x=1 中"));
    fs::write(versions.join("v6.md"), &v6).unwrap();
    cases.push(("v6.md".into(), v6, v6_exp));
    let mut v10 = vec![0xFFu8, 0xFE, 0x00, 0xD8];
    for unit in format!("旧 {clean}?xsec_token=SECRET_R7_V10&q=&#60; 中").encode_utf16() {
        v10.extend_from_slice(&unit.to_le_bytes());
    }
    let mut v10_exp = vec![0xFFu8, 0xFE, 0x00, 0xD8];
    for unit in format!("旧 {clean}?q=&#60; 中").encode_utf16() {
        v10_exp.extend_from_slice(&unit.to_le_bytes());
    }
    fs::write(versions.join("v10.md"), &v10).unwrap();
    cases.push(("v10.md".into(), v10, v10_exp));
    let before: Vec<Vec<u8>> = cases
        .iter()
        .map(|(name, _, _)| {
            if name.ends_with(".md") {
                fs::read(versions.join(name)).unwrap()
            } else {
                fs::read(files.join(format!("{name}.bin"))).unwrap()
            }
        })
        .collect();
    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    let rel = item_dir.strip_prefix(&root).unwrap();
    let out_item = exported.output_dir.join("library").join(rel);
    for (name, input, expected) in &cases {
        let out = if name.ends_with(".md") {
            fs::read(out_item.join("versions").join(name)).unwrap()
        } else {
            fs::read(out_item.join("files").join(format!("{name}.bin"))).unwrap()
        };
        assert_eq!(out, *expected, "exact entity/UTF-16 bytes expected for {name}");
        assert_eq!(out.len(), expected.len());
        assert!(
            !out.windows(b"SECRET_R7_".len()).any(|w| w == b"SECRET_R7_")
                && !out.windows(b"S\0E\0C\0R\0E\0T\0_\0".len()).any(|w| w == b"S\0E\0C\0R\0E\0T\0_\0"),
            "token leaked for {name}"
        );
        assert!(!out.windows(3).any(|w| w == [0xEF, 0xBF, 0xBD]), "no U+FFFD in {name}");
    }
    for (index, (name, _, _)) in cases.iter().enumerate() {
        let local = if name.ends_with(".md") {
            fs::read(versions.join(name)).unwrap()
        } else {
            fs::read(files.join(format!("{name}.bin"))).unwrap()
        };
        assert_eq!(local, before[index], "local bytes unchanged for {name}");
    }
}


fn r8_enc_all(input: &str, lower: bool) -> String {
    let mut out = String::with_capacity(input.len() * 3);
    for byte in input.as_bytes() {
        if lower {
            out.push_str(&format!("%{byte:02x}"));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn r8_percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let high = (bytes[i + 1] as char).to_digit(16);
            let low = (bytes[i + 2] as char).to_digit(16);
            if let (Some(high), Some(low)) = (high, low) {
                out.push(((high << 4) | low) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn r8_single_deletion(original: &[u8], cleaned: &[u8]) -> bool {
    if cleaned.len() >= original.len() {
        return false;
    }
    let mut prefix = 0usize;
    while prefix < cleaned.len() && original[prefix] == cleaned[prefix] {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix < cleaned.len() - prefix
        && original[original.len() - 1 - suffix] == cleaned[cleaned.len() - 1 - suffix]
    {
        suffix += 1;
    }
    prefix + suffix == cleaned.len()
}

#[test]
fn boundary_round8_public_tree_matrix_scrubs_delimiters_bare_and_entities() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let id = "6b2a736d000000000902d745";
    let clean = format!("https://www.xiaohongshu.com/explore/{id}");
    let fw_host = "ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ";
    let md = format!(
        "# 第八轮边界\n\n\
         - AMP_BEFORE: h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}&foo%3Fxsec_token%3DSECRET_R8_AMP\n\
         - SEMI_BEFORE: h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id};foo%3Fxsec_token%3DSECRET_R8_SEMI\n\
         - AMP_ENC: h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}%26foo%3Fxsec_token%3DSECRET_R8_AMP_ENC\n\
         - PCT_Q: {clean}%3Fxsec_token%3DSECRET_R8_PCTQ\n\
         - ENT_Q: {clean}&#63;xsec_token=SECRET_R8_ENTQ\n\
         - HEX_Q: {clean}&#x3f;xsec_token=SECRET_R8_HEXQ\n\
         - QUEST: {clean}&quest;xsec_token=SECRET_R8_QUEST\n\
         - E59: {clean}?foo=1&#59;xsec_token=SECRET_R8_E59&bar=2\n\
         - E38: {clean}?foo=1&#38;xsec_token=SECRET_R8_E38\n\
         - E3D: {clean}?xsec_token&#x3d;SECRET_R8_E3D\n\
         - E61: {clean}?xsec_token&#61;SECRET_R8_E61\n\
         - PCT_SEMI: {clean}?foo=1%3Bxsec_token%3DSECRET_R8_PCT_SEMI\n\
         - PCT_AMP: {clean}?foo=1%26xsec_token%3DSECRET_R8_PCT_AMP\n\
         - PCT_KEY: {clean}?xsec%5Ftoken=SECRET_R8_PCT_KEY\n\
         - DBL_KEY: {clean}?%2578sec_token=SECRET_R8_DBL_KEY\n\
         - FULLWIDTH: {fw_host}/explore/{id}?xsec_token=SECRET_R8_FW\n\
         - USERINFO: user@www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_R8_UI\n\
         - USERINFO_ENC: user%3Apass%40www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_R8_UIENC\n\
         - KEEP_ENTITIES: {clean}?q=&#60;&#62;&quot;&apos;\n\
         - KEEP_HEX: {clean}?q=&#x3c;x&#x3e;\n\
         - NESTED_PCT_UTM: https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}%3Fxsec_token%3DSECRET_R8_NP&utm_source=keep_outer\n\
         - KEEP_NONXHS: https://example.com/post?xsec_token=KEEP_R8&utm_source=keep&type=note&source=web\n"
    );
    let html = format!(
        "<!doctype html><html><body><p>正文保留</p>\
         <a href=\"{clean}&#63;xsec_token=SECRET_R8_HTML_ENT\">e</a>\
         <a href=\"{fw_host}/explore/{id}?xsec_token=SECRET_R8_HTML_FW\">fw</a>\
         <a href=\"user@www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_R8_HTML_UI\">ui</a>\
         </body></html>"
    );
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/boundary-r8".to_string(),
            title: "第八轮边界".to_string(),
            site: "example.com".to_string(),
            excerpt: Some(format!("{clean}&#63;xsec_token=SECRET_R8_EXCERPT")),
            ..Default::default()
        },
        note: format!("备注 {clean}&#63;xsec_token=SECRET_R8_NOTE&q=&#60;"),
        article: Some(CaptureArticle {
            markdown: md.clone(),
            html: html.clone(),
            text: md.clone(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let id_actual = report.items[0].clone();
    let item_dir = item_dir_of(&root, &id_actual);
    let content = fs::read_to_string(item_dir.join("files/content.md")).unwrap();
    assert!(!content.to_lowercase().contains("secret_r8_"), "{content}");
    for expected in [
        format!("- AMP_BEFORE: h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}&foo"),
        format!("- SEMI_BEFORE: h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id};foo"),
        format!("- AMP_ENC: h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}%26foo"),
        format!("- PCT_Q: {clean}"),
        format!("- ENT_Q: {clean}"),
        format!("- HEX_Q: {clean}"),
        format!("- QUEST: {clean}"),
        format!("- E59: {clean}?foo=1&bar=2"),
        format!("- E38: {clean}?foo=1"),
        format!("- E3D: {clean}"),
        format!("- E61: {clean}"),
        format!("- PCT_SEMI: {clean}?foo=1"),
        format!("- PCT_AMP: {clean}?foo=1"),
        format!("- PCT_KEY: {clean}"),
        format!("- DBL_KEY: {clean}"),
        format!("- FULLWIDTH: {fw_host}/explore/{id}"),
        format!("- USERINFO: user@www.xiaohongshu.com/explore/{id}"),
        format!("- USERINFO_ENC: user%3Apass%40www.xiaohongshu.com/explore/{id}"),
        format!("- KEEP_ENTITIES: {clean}?q=&#60;&#62;&quot;&apos;"),
        format!("- KEEP_HEX: {clean}?q=&#x3c;x&#x3e;"),
        format!("- NESTED_PCT_UTM: https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}&utm_source=keep_outer"),
        "- KEEP_NONXHS: https://example.com/post?xsec_token=KEEP_R8&utm_source=keep&type=note&source=web".to_string(),
    ] {
        assert!(content.contains(&expected), "missing: {expected}\n{content}");
    }
    let snapshot = fs::read_to_string(item_dir.join("files/snapshot.html")).unwrap_or_default();
    assert!(!snapshot.to_lowercase().contains("secret_r8_"), "{snapshot}");
    assert!(snapshot.contains("正文保留"), "{snapshot}");
    let item_json = fs::read_to_string(item_dir.join("item.json")).unwrap();
    assert!(!item_json.to_lowercase().contains("secret_r8_"), "{item_json}");
    let quiet_md = lib.export_quiet_markdown(&id_actual, false).unwrap().markdown;
    let quiet_xml = lib.export_quiet_docxml(&id_actual, false).unwrap().xml;
    let article_export = lib
        .article_markdown_for_export(&id_actual, false, "zh-CN")
        .unwrap()
        .unwrap();
    for output in [quiet_md.as_str(), quiet_xml.as_str(), article_export.as_str()] {
        assert!(
            !output.to_lowercase().contains("secret_r8_"),
            "public output leaked: {output}"
        );
    }
    let legacy = item_dir.join("files/legacy-r8.txt");
    fs::write(
        &legacy,
        format!("{clean}%3Fxsec_token=SECRET_R8_M1&xsec_token=SECRET_R8_M2\n{clean}&#63;xsec_token=SECRET_R8_M3&q=&#60;\n"),
    )
    .unwrap();
    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    fn walk_files_r8(root: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        while let Some(path) = stack.pop() {
            if path.is_dir() {
                for entry in fs::read_dir(&path).unwrap().flatten() {
                    stack.push(entry.path());
                }
            } else if path.is_file() {
                out.push(path);
            }
        }
        out
    }
    for path in walk_files_r8(&exported.output_dir) {
        let bytes = fs::read(&path).unwrap();
        assert!(
            !bytes
                .windows(b"secret_r8_".len())
                .any(|w| w.eq_ignore_ascii_case(b"secret_r8_")),
            "export leaked in {}",
            path.display()
        );
    }
    assert!(
        fs::read_to_string(&legacy).unwrap().contains("SECRET_R8_M2"),
        "local legacy bytes must stay untouched"
    );
}

#[test]
fn export_copy_scrubs_review8_large_lowercase_mixed_and_malformed_utf16_losslessly() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/big-r8".to_string(),
            title: "大文件实体".to_string(),
            site: "example.com".to_string(),
            ..Default::default()
        },
        article: Some(CaptureArticle {
            markdown: "# 大文件实体\n\n正文".to_string(),
            html: "<p>正文</p>".to_string(),
            text: "正文".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    let id = report.items[0].clone();
    let item_dir = item_dir_of(&root, &id);
    let files = item_dir.join("files");
    let versions = item_dir.join("versions");
    fs::create_dir_all(&files).unwrap();
    fs::create_dir_all(&versions).unwrap();
    let note = "6b2a736d000000000902d745";
    let clean = format!("https://www.xiaohongshu.com/explore/{note}");
    let raw_leaf = format!("{clean}?xsec_token=SECRET_R8_BIG&foo=1");
    let clean_leaf = format!("{clean}?foo=1");
    let mut big_lower = vec![0x80u8];
    let mut encoded = raw_leaf.clone();
    for _ in 0..9 {
        encoded = r8_enc_all(&encoded, true);
    }
    big_lower.extend_from_slice(encoded.as_bytes());
    big_lower.extend_from_slice(b" tail");
    assert!(big_lower.len() > 1024 * 1024);
    let mut big_mixed = vec![0x81u8];
    let mut encoded_mixed = raw_leaf.clone();
    for layer in 0..9 {
        encoded_mixed = r8_enc_all(&encoded_mixed, layer % 2 == 0);
    }
    big_mixed.extend_from_slice(encoded_mixed.as_bytes());
    big_mixed.extend_from_slice(b" tail");
    assert!(big_mixed.len() > 1024 * 1024);
    fs::write(files.join("big_lower.bin"), &big_lower).unwrap();
    fs::write(files.join("big_mixed.bin"), &big_mixed).unwrap();
    // Malformed UTF-16LE with lone high surrogate, and huge lowercase 9-layer candidate.
    let mut utf16_big = vec![0xFFu8, 0xFE, 0x00, 0xD8];
    let utf16_body = format!("旧 {raw_leaf} 中");
    let utf16_leaf_input = {
        let mut encoded_utf16 = utf16_body;
        for _ in 0..9 {
            encoded_utf16 = r8_enc_all(&encoded_utf16, true);
        }
        encoded_utf16
    };
    for unit in utf16_leaf_input.encode_utf16() {
        utf16_big.extend_from_slice(&unit.to_le_bytes());
    }
    assert!(utf16_big.len() > 2 * 1024 * 1024);
    fs::write(versions.join("vbig.md"), &utf16_big).unwrap();
    // Mixed-case HTML entities around a token in unknown binary.
    let entity_case_input = format!(
        "<html><body>pre {clean}?q=&#x3c;&#X3C;&lt;&LT;&#60;&xsec_token=SECRET_R8_ENTCASE&foo=1 post</body></html>"
    );
    let entity_case_expected = format!(
        "<html><body>pre {clean}?q=&#x3c;&#X3C;&lt;&LT;&#60;&foo=1 post</body></html>"
    );
    let mut entity_case_bytes = vec![0x80u8];
    entity_case_bytes.extend_from_slice(entity_case_input.as_bytes());
    fs::write(files.join("entity_case.bin"), &entity_case_bytes).unwrap();
    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    let rel = item_dir.strip_prefix(&root).unwrap();
    let out_item = exported.output_dir.join("library").join(rel);
    for (name, original, clean_leaf_expected, pad_byte) in [
        ("big_lower.bin", &big_lower, &clean_leaf, 0x80u8),
        ("big_mixed.bin", &big_mixed, &clean_leaf, 0x81u8),
    ] {
        let out = fs::read(out_item.join("files").join(name)).unwrap();
        assert!(r8_single_deletion(original, &out), "{name}: must be pure deletion");
        assert!(out.len() < original.len(), "{name}: token span must be removed");
        assert_eq!(out[0], pad_byte, "{name}: prefix byte preserved");
        assert!(out.ends_with(b" tail"), "{name}: tail preserved");
        assert!(!out.windows(3).any(|w| w == [0xEF, 0xBF, 0xBD]), "{name}: no U+FFFD");
        let body = &out[1..out.len() - 5];
        let mut decoded = String::from_utf8(body.to_vec()).unwrap();
        for _ in 0..9 {
            decoded = r8_percent_decode(&decoded);
        }
        assert_eq!(decoded, clean_leaf_expected.as_str(), "{name}: decoded leaf mismatch");
        assert!(!decoded.to_lowercase().contains("secret_r8_"), "{name}: token leaked");
        let local = fs::read(files.join(name)).unwrap();
        assert_eq!(local, *original, "{name}: local bytes unchanged");
    }
    let out_utf16 = fs::read(out_item.join("versions").join("vbig.md")).unwrap();
    assert!(
        r8_single_deletion(&utf16_big, &out_utf16),
        "vbig.md must be pure deletion in UTF-16 bytes"
    );
    assert!(out_utf16.starts_with(&[0xFF, 0xFE, 0x00, 0xD8]), "vbig: BOM + lone surrogate preserved");
    assert!(!out_utf16.windows(2).any(|w| w == [0xFD, 0xFF]), "vbig: no U+FFFD code unit");
    assert!(out_utf16.len() % 2 == 0, "vbig: UTF-16 alignment preserved");
    let units: Vec<u16> = out_utf16[2..]
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    let body_units = &units[1..];
    let decoded_utf16 = String::from_utf16_lossy(body_units);
    let mut decoded9 = decoded_utf16.clone();
    for _ in 0..9 {
        decoded9 = r8_percent_decode(&decoded9);
    }
    assert_eq!(decoded9, format!("旧 {clean_leaf} 中"), "vbig decoded leaf mismatch");
    assert!(!decoded9.to_lowercase().contains("secret_r8_"), "vbig token leaked");
    assert_eq!(fs::read(versions.join("vbig.md")).unwrap(), utf16_big, "vbig local unchanged");
    let out_entity = fs::read(out_item.join("files").join("entity_case.bin")).unwrap();
    let mut expected_entity = vec![0x80u8];
    expected_entity.extend_from_slice(entity_case_expected.as_bytes());
    assert_eq!(out_entity, expected_entity, "mixed-case entities preserved byte-exactly");
    assert!(!out_entity.to_ascii_lowercase().windows(b"secret_r8_".len()).any(|w| w == b"secret_r8_"));
    assert_eq!(fs::read(files.join("entity_case.bin")).unwrap(), entity_case_bytes);
}

#[test]
fn boundary_round9_public_tree_matrix_scrubs_fullwidth_layers_entities_and_parity() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let id = "6b2a736d000000000902d745";
    let clean = format!("https://www.xiaohongshu.com/explore/{id}");
    let fw_host = "ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ";
    let vectors: Vec<(&str, String, String)> = vec![
        (
            "FW_SCHEME",
            format!("ｈｔｔｐｓ：／／{fw_host}/explore/{id}?xsec_token=SECRET_R9_FW_SCHEME"),
            format!("ｈｔｔｐｓ：／／{fw_host}/explore/{id}"),
        ),
        (
            "FW_Q",
            format!("{clean}？xsec_token=SECRET_R9_FW_Q"),
            clean.clone(),
        ),
        (
            "FW_AMP",
            format!("{clean}?foo=1＆xsec_token=SECRET_R9_FW_AMP"),
            format!("{clean}?foo=1"),
        ),
        (
            "FW_AMP2",
            format!("{clean}?xsec_token=SECRET_R9_FW_AMP2＆foo=1"),
            format!("{clean}?foo=1"),
        ),
        (
            "FW_PATH_Q",
            format!("{fw_host}／explore／{id}？xsec_token=SECRET_R9_FW_PATH_Q"),
            format!("{fw_host}／explore／{id}"),
        ),
        (
            "FW_BARE_Q",
            format!("{fw_host}/explore/{id}？xsec_token=SECRET_R9_FW_BARE_Q"),
            format!("{fw_host}/explore/{id}"),
        ),
        (
            "AFTER_AMP",
            format!("https://example.com/go?u=h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}&foo%3Fxsec_token%3DSECRET_R9_AFTER_AMP"),
            format!("https://example.com/go?u=h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}&foo"),
        ),
        (
            "AFTER_SEMI",
            format!("https://example.com/go?u=h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id};foo%3Fxsec_token%3DSECRET_R9_AFTER_SEMI"),
            format!("https://example.com/go?u=h%74tps%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id};foo"),
        ),
        (
            "PCT_HASH_PATH",
            format!("{clean}%23foo?xsec_token=SECRET_R9_PCT_HASH_PATH"),
            format!("{clean}%23foo"),
        ),
        (
            "PCT_Q_PATH",
            format!("{clean}%3Ffoo?xsec_token=SECRET_R9_PCT_Q_PATH"),
            format!("{clean}%3Ffoo"),
        ),
        (
            "ENT_HASH_MIX",
            format!("{clean}?foo=1&#35;bar&#63;xsec_token=SECRET_R9_ENT_HASH_MIX"),
            format!("{clean}?foo=1&#35;bar"),
        ),
        (
            "MIX_HASH_Q",
            format!("{clean}%23&#x3f;xsec_token=SECRET_R9_MIX_HASH_Q"),
            format!("{clean}%23"),
        ),
        (
            "FRAG_Q",
            format!("{clean}#frag?xsec_token=SECRET_R9_FRAG_Q"),
            format!("{clean}#frag"),
        ),
        (
            "FRAG_ENTQ",
            format!("{clean}#frag&#63;xsec_token=SECRET_R9_FRAG_ENTQ"),
            format!("{clean}#frag"),
        ),
        (
            "FRAG_PCT",
            format!("{clean}#frag%3Fxsec_token%3DSECRET_R9_FRAG_PCT"),
            format!("{clean}#frag"),
        ),
        (
            "PCTVAL",
            format!("{clean}?xsec_token=SECRET_R9_PCTVAL%3Fa%23b&utm_source=keep"),
            clean.clone(),
        ),
        (
            "DBL_ENT_AMP",
            format!("{clean}&amp;#63;xsec_token=SECRET_R9_DBL_ENT_AMP"),
            clean.clone(),
        ),
        (
            "ENT_PCT_Q",
            format!("{clean}&percnt;3Fxsec_token=SECRET_R9_ENT_PCT_Q"),
            clean.clone(),
        ),
        (
            "NAMED_PCT_Q",
            format!("{clean}&percnt;3Fxsec_token=SECRET_R9_NAMED_PCT_Q"),
            clean.clone(),
        ),
        (
            "PERIOD_HOST",
            format!("www&period;xiaohongshu&period;com/explore/{id}?xsec_token=SECRET_R9_PERIOD_HOST"),
            format!("www&period;xiaohongshu&period;com/explore/{id}"),
        ),
        (
            "SOL_SCHEME",
            format!("https&sol;&sol;www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_R9_SOL_SCHEME"),
            format!("https&sol;&sol;www.xiaohongshu.com/explore/{id}"),
        ),
        (
            "OUTER_UTM_ENT",
            format!("https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}%3Fxsec_token%3DSECRET_R9_OUTER_UTM&#59;utm_source=keep_outer"),
            format!("https://example.com/go?u=https%3A%2F%2Fwww.xiaohongshu.com%2Fexplore%2F{id}&#59;utm_source=keep_outer"),
        ),
    ];
    let title = "第九轮边界";
    let body: String = vectors
        .iter()
        .map(|(name, input, _output)| format!("- {name}: {input}"))
        .collect::<Vec<_>>()
        .join("\n");
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/boundary-r9".to_string(),
            title: title.to_string(),
            site: "example.com".to_string(),
            excerpt: Some(body.clone()),
            ..Default::default()
        },
        note: body.clone(),
        article: Some(CaptureArticle {
            markdown: body.clone(),
            html: format!(
                "<!doctype html><html><body><pre>{body}</pre><a href=\"{clean}&#63;xsec_token=SECRET_R9_HTML_ENT\">ent</a><a href=\"{fw_host}/explore/{id}?xsec_token=SECRET_R9_HTML_FW\">fw</a></body></html>"
            ),
            text: body.clone(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let item_id = report.items[0].clone();
    let item_dir = item_dir_of(&root, &item_id);
    let content = fs::read_to_string(item_dir.join("files/content.md")).unwrap();
    if !content.trim().is_empty() {
    if !content.trim().is_empty() {
            for (name, _input, expected) in &vectors {
                assert!(content.contains(&format!("- {name}: {expected}")), "{name}
    {content}");
            }
        }
    }

    let snapshot = fs::read_to_string(item_dir.join("files/snapshot.html")).unwrap_or_default();
    let item = fs::read_to_string(item_dir.join("item.json")).unwrap();
    let quiet_md = lib.export_quiet_markdown(&item_id, false).unwrap().markdown;
    let article_export = lib
        .article_markdown_for_export(&item_id, false, "zh-CN")
        .unwrap()
        .unwrap();
    for (label, text) in [
        ("content", &content),
        ("snapshot", &snapshot),
        ("item", &item),
        ("quiet", &quiet_md),
        ("article_export", &article_export),
    ] {
        assert!(!text.to_lowercase().contains("secret_r9_"), "{label} leaked: {text}");
    }
    assert_no_prefix_in_tree(&root, "SECRET_R9_");
    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    assert_no_prefix_in_tree(&exported.output_dir, "SECRET_R9_");
    let query = format!("{:?}", lib.query(&fullfold_core::Filter::default(), fullfold_core::Sort::AddedDesc, 0, 20).unwrap());
    assert!(!query.to_lowercase().contains("secret_r9_"), "{query}");
}

#[test]
fn boundary_round10_public_tree_matrix_scrubs_review10_vectors_and_preserves_non_xhs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let id = "6b2a736d000000000902d745";
    let clean = format!("https://www.xiaohongshu.com/explore/{id}");
    let fw_host = "ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ";
    let deep = format!(
        "https%2525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/{id}?foo=1"
    );
    let deep_input = format!(
        "https%2525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_R10_NEST25&foo=1"
    );
    let nested_ent_input = format!(
        "{clean}&amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_R10_NESTENT9&foo=1"
    );
    let nested_ent_expected = format!(
        "{clean}&amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"
    );
    let vectors: Vec<(&str, String, String)> = vec![
        (
            "FWAMP_EQ",
            format!("{clean}?xsec_token＆#61;SECRET_R10_FWAMP_EQ"),
            clean.clone(),
        ),
        (
            "FWAMP_SEP",
            format!("{clean}?foo=1＆#38;xsec_token=SECRET_R10_FWAMP_SEP"),
            format!("{clean}?foo=1"),
        ),
        (
            "FWAMP_BAREHOST",
            format!("www＆period;xiaohongshu＆period;com/explore/{id}?xsec_token=SECRET_R10_FWAMP_BAREHOST"),
            format!("www＆period;xiaohongshu＆period;com/explore/{id}"),
        ),
        (
            "FW_PCT_BAREHOST",
            format!("www％2Exiaohongshu％2Ecom/explore/{id}?utm_source=keep&xsec_token=SECRET_R10_PCTHOST"),
            format!("www％2Exiaohongshu％2Ecom/explore/{id}"),
        ),
        (
            "FW_PCT_SCHEME",
            format!("https％3A//www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_R10_PCTSCHEME"),
            format!("https％3A//www.xiaohongshu.com/explore/{id}"),
        ),
        (
            "PCT_FW_KEY",
            format!("{clean}?%EF%BD%98%EF%BD%93%EF%BD%85%EF%BD%83%EF%BC%BF%EF%BD%94%EF%BD%8F%EF%BD%8B%EF%BD%85%EF%BD%8E=SECRET_R10_PCTKEY"),
            clean.clone(),
        ),
        (
            "PCT_FW_KEY_EQ",
            format!("{clean}?%EF%BD%98%EF%BD%93%EF%BD%85%EF%BD%83%EF%BC%BF%EF%BD%94%EF%BD%8F%EF%BD%8B%EF%BD%85%EF%BD%8E%EF%BC%9DSECRET_R10_PCTKEYEQ"),
            clean.clone(),
        ),
        (
            "SMALL_Q",
            format!("{clean}﹖xsec_token=SECRET_R10_SMALLQ"),
            clean.clone(),
        ),
        (
            "SMALL_AMP",
            format!("{clean}?foo=1﹠xsec_token=SECRET_R10_SMALLAMP"),
            format!("{clean}?foo=1"),
        ),
        (
            "SMALL_SEMI",
            format!("{clean}?foo=1﹔xsec_token=SECRET_R10_SMALLSEMI"),
            format!("{clean}?foo=1"),
        ),
        (
            "NEST_COLON_13",
            format!("https%2525252525252525252525253A//www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_R10_NEST13&foo=1"),
            format!("https%2525252525252525252525253A//www.xiaohongshu.com/explore/{id}?foo=1"),
        ),
        ("NEST_COLON_25", deep_input, deep),
        (
            "FW_PCT_PATH_Q",
            format!("{clean}％3Fxsec_token=SECRET_R10_PCTPATHQ"),
            clean.clone(),
        ),
        (
            "NEST_ENT9_SUFFIX",
            nested_ent_input,
            nested_ent_expected,
        ),
        (
            "NONXHS_NEST_PLAIN",
            "https://example.com/page?q=foo?xsec_token=KEEP_R10_NEST_PLAIN".to_string(),
            "https://example.com/page?q=foo?xsec_token=KEEP_R10_NEST_PLAIN".to_string(),
        ),
        (
            "NONXHS_NEST_URL",
            "https://example.com/page?next=https://example.com/x?xsec_token=KEEP_R10_NEST_URL".to_string(),
            "https://example.com/page?next=https://example.com/x?xsec_token=KEEP_R10_NEST_URL".to_string(),
        ),
        (
            "NONXHS_NEST_ENC",
            "https://example.com/page?next=https%3A%2F%2Fexample.com%2Fx%3Fxsec_token%3DKEEP_R10_NEST_ENC".to_string(),
            "https://example.com/page?next=https%3A%2F%2Fexample.com%2Fx%3Fxsec_token%3DKEEP_R10_NEST_ENC".to_string(),
        ),
        (
            "PSEUDO_HOST_Q",
            format!("https://foo%3Fx.xiaohongshu.com/explore/{id}?utm_source=keep_pseudo_r10&xsec_token=SECRET_R10_PSEUDO"),
            format!("https://foo%3Fx.xiaohongshu.com/explore/{id}?utm_source=keep_pseudo_r10"),
        ),
        (
            "PSEUDO_HOST_SLASH",
            format!("https://evil.com%2Fwww.xiaohongshu.com/explore/{id}?utm_source=keep_pseudo2_r10&xsec_token=SECRET_R10_PSEUDO2"),
            format!("https://evil.com%2Fwww.xiaohongshu.com/explore/{id}?utm_source=keep_pseudo2_r10"),
        ),
    ];
    let body: String = vectors
        .iter()
        .map(|(name, input, _expected)| format!("- {name}: {input}"))
        .collect::<Vec<_>>()
        .join("\n");
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/boundary-r10".to_string(),
            title: "第十轮边界".to_string(),
            site: "example.com".to_string(),
            excerpt: Some(body.clone()),
            ..Default::default()
        },
        note: body.clone(),
        article: Some(CaptureArticle {
            markdown: body.clone(),
            html: format!(
                "<!doctype html><html><body><pre>{body}</pre><a href=\"{clean}＆#63;xsec_token=SECRET_R10_HTML\">e</a><a href=\"{fw_host}/explore/{id}?xsec_token=SECRET_R10_HTML_FW\">fw</a></body></html>"
            ),
            text: body.clone(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let item_id = report.items[0].clone();
    let item_dir = item_dir_of(&root, &item_id);
    let content = fs::read_to_string(item_dir.join("files/content.md")).unwrap();
    if !content.trim().is_empty() {
        for (name, _input, expected) in &vectors {
            assert!(content.contains(&format!("- {name}: {expected}")), "{name}\n{content}");
        }
    }
    let snapshot = fs::read_to_string(item_dir.join("files/snapshot.html")).unwrap_or_default();
    let item = fs::read_to_string(item_dir.join("item.json")).unwrap();
    let quiet_md = lib.export_quiet_markdown(&item_id, false).unwrap().markdown;
    let article_export = lib
        .article_markdown_for_export(&item_id, false, "zh-CN")
        .unwrap()
        .unwrap();
    for (label, text) in [
        ("content", &content),
        ("snapshot", &snapshot),
        ("item", &item),
        ("quiet", &quiet_md),
        ("article_export", &article_export),
    ] {
        assert!(!text.to_lowercase().contains("secret_r10_"), "{label} leaked: {text}");
    }
    assert_no_prefix_in_tree(&root, "SECRET_R10_");
    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    assert_no_prefix_in_tree(&exported.output_dir, "SECRET_R10_");
    let query = format!(
        "{:?}",
        lib.query(
            &fullfold_core::Filter::default(),
            fullfold_core::Sort::AddedDesc,
            0,
            20
        )
        .unwrap()
    );
    assert!(!query.to_lowercase().contains("secret_r10_"), "{query}");
    assert!(content.contains("KEEP_R10_NEST_PLAIN"), "{content}");
    assert!(content.contains("keep_pseudo_r10"), "{content}");
}

#[test]
fn boundary_round11_public_tree_matrix_scrubs_nfkc_entity_percent_layers_and_preserves_non_xhs() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let id = "6b2a736d000000000902d745";
    let clean = format!("https://www.xiaohongshu.com/explore/{id}");
    let vectors: Vec<(&str, String, String)> = vec![
        ("NEST_COLON_26", r#"https%252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC26&foo=1"#.to_string(), r#"https%252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#.to_string()),
        ("NEST_COLON_30", r#"https%25252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC30&foo=1"#.to_string(), r#"https%25252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#.to_string()),
        ("NEST_COLON_35", r#"https%252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC35&foo=1"#.to_string(), r#"https%252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#.to_string()),
        ("NEST_COLON_39", r#"https%25252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC39&foo=1"#.to_string(), r#"https%25252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#.to_string()),
        ("NEST_COLON_40", r#"https%2525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC40&foo=1"#.to_string(), r#"https%2525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#.to_string()),
        ("NEST_COLON_41", r#"https%252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC41&foo=1"#.to_string(), r#"https%252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#.to_string()),
        ("NEST_COLON_42", r#"https%25252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC42&foo=1"#.to_string(), r#"https%25252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#.to_string()),
        ("NEST_COLON_45", r#"https%25252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC45&foo=1"#.to_string(), r#"https%25252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#.to_string()),
        ("NEST_COLON_48", r#"https%25252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC48&foo=1"#.to_string(), r#"https%25252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#.to_string()),
        ("NEST_COLON_49", r#"https%2525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NC49&foo=1"#.to_string(), r#"https%2525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#.to_string()),
        ("NEST_Q_41", r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%252525252525252525252525252525252525252525252525252525252525252525252525252525253Fxsec_token=SECRET_NQ41&foo=1"#.to_string(), r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%252525252525252525252525252525252525252525252525252525252525252525252525252525253Ffoo=1"#.to_string()),
        ("NEST_Q_48", r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%25252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253Fxsec_token=SECRET_NQ48&foo=1"#.to_string(), r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%25252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253Ffoo=1"#.to_string()),
        ("NEST_Q_49", r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%2525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253Fxsec_token=SECRET_NQ49&foo=1"#.to_string(), r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745%2525252525252525252525252525252525252525252525252525252525252525252525252525252525252525252525253Ffoo=1"#.to_string()),
        ("NEST_ENT_9", r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE9&foo=1"#.to_string(), r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"#.to_string()),
        ("NEST_ENT_12", r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE12&foo=1"#.to_string(), r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"#.to_string()),
        ("NEST_ENT_20", r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE20&foo=1"#.to_string(), r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"#.to_string()),
        ("NEST_ENT_30", r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE30&foo=1"#.to_string(), r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"#.to_string()),
        ("NEST_ENT_48", r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE48&foo=1"#.to_string(), r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"#.to_string()),
        ("NEST_ENT_49", r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;xsec_token=SECRET_NE49&foo=1"#.to_string(), r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;amp;#63;foo=1"#.to_string()),
        ("NONXHS_Q_NOEQ_ENC", r#"https://example.com/page?foo%3Fxsec_token%3DKEEP_NOEQ"#.to_string(), r#"https://example.com/page?foo%3Fxsec_token%3DKEEP_NOEQ"#.to_string()),
        ("NONXHS_Q_ALL_ENC", r#"https://example.com/page?%66%6F%6F%3Fxsec_token%3DKEEP_ALLEQ"#.to_string(), r#"https://example.com/page?%66%6F%6F%3Fxsec_token%3DKEEP_ALLEQ"#.to_string()),
        ("NONXHS_Q_XSEC_ENC_ONLY", r#"https://example.com/page?xsec_token%3DKEEP_ENC_ONLY"#.to_string(), r#"https://example.com/page?xsec_token%3DKEEP_ENC_ONLY"#.to_string()),
        ("NONXHS_Q_XSEC_ENC_WITH_EQ", r#"https://example.com/page?xsec_token%3DKEEP_ENC_EQ&foo=1"#.to_string(), r#"https://example.com/page?xsec_token%3DKEEP_ENC_EQ&foo=1"#.to_string()),
        ("NONXHS_NEST_ENC_U", r#"https://example.com/go?u=https%3A%2F%2Fexample.com%2Fx%3Fxsec_token%3DKEEP_U&utm_source=keep_outer"#.to_string(), r#"https://example.com/go?u=https%3A%2F%2Fexample.com%2Fx%3Fxsec_token%3DKEEP_U&utm_source=keep_outer"#.to_string()),
        ("XHS_ENCODED_NONKEY", r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?%66%6F%6F%3Dbar&type=note&source=web"#.to_string(), r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?%66%6F%6F%3Dbar&type=note&source=web"#.to_string()),
        ("XHS_PLAIN_NONKEY", r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo%3Dbar&type=note&source=web"#.to_string(), r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo%3Dbar&type=note&source=web"#.to_string()),
        ("XHS_ENCODED_EQ_VAL", r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=bar%3Dbaz&type=note&source=web"#.to_string(), r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=bar%3Dbaz&type=note&source=web"#.to_string()),
        ("AMP_DBL_Q_SUFFIX", r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;#63;xsec_token=SECRET_E1&foo=1"#.to_string(), r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&amp;#63;foo=1"#.to_string()),
        ("AMP_DBL_AMP_MID", r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&amp;#38;xsec_token=SECRET_E2&bar=2"#.to_string(), r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1&bar=2"#.to_string()),
        ("FRAC_SLASH_FULLWIDTH_HOST", r#"https:∕∕ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/6b2a736d000000000902d745?xsec_token=SECRET_FRACFW"#.to_string(), r#"https:∕∕ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/6b2a736d000000000902d745"#.to_string()),
        ("RATIO_COLON_SCHEME", r#"https∶//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_RATIO"#.to_string(), r#"https∶//www.xiaohongshu.com/explore/6b2a736d000000000902d745"#.to_string()),
        ("NONXHS_NEST_XHS_LITERAL", r#"https://example.com/go?u=https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NXHS&utm_source=keep_outer"#.to_string(), r#"https://example.com/go?u=https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&utm_source=keep_outer"#.to_string()),
        ("NFKC_DOT_BAREHOST", r#"www․xiaohongshu․com/explore/6b2a736d000000000902d745?xsec_token=SECRET_NFKC_DOT"#.to_string(), r#"www․xiaohongshu․com/explore/6b2a736d000000000902d745"#.to_string()),
        ("NFKC_DOT_BAREHOST_U", r#"www․xiaohongshu․com/explore/6b2a736d000000000902d745?utm_source=keep&xsec_token=SECRET_NFKC_DOT2"#.to_string(), r#"www․xiaohongshu․com/explore/6b2a736d000000000902d745"#.to_string()),
        ("NFKC_FE16_Q", r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745︖xsec_token=SECRET_FE16Q"#.to_string(), r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#.to_string()),
        ("NFKC_FE14_SEMI", r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1︔xsec_token=SECRET_FE14"#.to_string(), r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?foo=1"#.to_string()),
        ("NFKC_2047_Q", r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745⁇xsec_token=SECRET_2047"#.to_string(), r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#.to_string()),
        ("NFKC_FE13_SCHEME", r#"https︓//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_FE13"#.to_string(), r#"https︓//www.xiaohongshu.com/explore/6b2a736d000000000902d745"#.to_string()),
        ("NFKC_EQUALS_NEST", r#"https://example.com/redirect/https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token⁼SECRET_207C"#.to_string(), r#"https://example.com/redirect/https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#.to_string()),
        ("NFKC_EQUALS_NEST2", r#"https://example.com/redirect/https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token₌SECRET_208C"#.to_string(), r#"https://example.com/redirect/https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#.to_string()),
        ("NFKC_DOT_SCHEME_HOST", r#"https⁚//ｗｗｗ․ｘｉａｏｈｏｎｇｓｈｕ․ｃｏｍ/explore/6b2a736d000000000902d745?xsec_token=SECRET_NFKC_DSH"#.to_string(), r#"https⁚//ｗｗｗ․ｘｉａｏｈｏｎｇｓｈｕ․ｃｏｍ/explore/6b2a736d000000000902d745"#.to_string()),
        ("ENT_PCT_BAREHOST", r#"www&#37;2Exiaohongshu&#37;2Ecom/explore/6b2a736d000000000902d745?xsec_token=SECRET_ENTPCT1"#.to_string(), r#"www&#37;2Exiaohongshu&#37;2Ecom/explore/6b2a736d000000000902d745"#.to_string()),
        ("ENT_PCT_BAREHOST2", r#"www&#x25;2Exiaohongshu&#x25;2Ecom/explore/6b2a736d000000000902d745?utm_source=keep&xsec_token=SECRET_ENTPCT2"#.to_string(), r#"www&#x25;2Exiaohongshu&#x25;2Ecom/explore/6b2a736d000000000902d745"#.to_string()),
        ("ENT_PCT_SCHEME_FW", r#"https&#37;3A//ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/6b2a736d000000000902d745?xsec_token=SECRET_ENTPCTFW"#.to_string(), r#"https&#37;3A//ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/6b2a736d000000000902d745"#.to_string()),
        ("ENT_PCT_SCHEME", r#"https&#37;3A//www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token=SECRET_ENTPCT"#.to_string(), r#"https&#37;3A//www.xiaohongshu.com/explore/6b2a736d000000000902d745"#.to_string()),
        ("ENT_PCT_HOST_ASCII_SCHEME", r#"https://www&#37;2Exiaohongshu&#37;2Ecom/explore/6b2a736d000000000902d745?xsec_token=SECRET_ENTPCTHOST"#.to_string(), r#"https://www&#37;2Exiaohongshu&#37;2Ecom/explore/6b2a736d000000000902d745"#.to_string()),
        ("ENT_PCT_PATH_Q", r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745&#37;3Fxsec_token=SECRET_ENTPCTPATH"#.to_string(), r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#.to_string()),
        ("ENT_PCT_QUERY_KEY", r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745?xsec_token&#37;3DSECRET_ENTPCTKEY"#.to_string(), r#"https://www.xiaohongshu.com/explore/6b2a736d000000000902d745"#.to_string()),
        ("NFKC_DOT_DOT", r#"www‥xiaohongshu‥com/explore/6b2a736d000000000902d745?xsec_token=SECRET_2025"#.to_string(), r#"www‥xiaohongshu‥com/explore/6b2a736d000000000902d745"#.to_string()),
        ("NFKC_ELLIPSIS_HOST", r#"www…xiaohongshu…com/explore/6b2a736d000000000902d745?xsec_token=SECRET_2026"#.to_string(), r#"www…xiaohongshu…com/explore/6b2a736d000000000902d745"#.to_string()),
    ];
    let body: String = vectors
        .iter()
        .map(|(name, input, _expected)| format!("- {name}: {input}"))
        .collect::<Vec<_>>()
        .join("\n");
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/boundary-r11".to_string(),
            title: "第十一轮边界".to_string(),
            site: "example.com".to_string(),
            excerpt: Some(body.clone()),
            ..Default::default()
        },
        note: body.clone(),
        article: Some(CaptureArticle {
            markdown: body.clone(),
            html: format!(
                "<!doctype html><html><body><pre>{body}</pre><a href=\"{clean}︖xsec_token=SECRET_R11_HTML_FE16\">a</a><a href=\"www&#37;2Exiaohongshu&#37;2Ecom/explore/{id}?xsec_token=SECRET_R11_HTML_ENTPCT\">b</a><a href=\"https://example.com/page?xsec_token%3DKEEP_R11_HTML\">c</a></body></html>"
            ),
            text: body.clone(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let item_id = report.items[0].clone();
    let item_dir = item_dir_of(&root, &item_id);
    let content = fs::read_to_string(item_dir.join("files/content.md")).unwrap();
    if !content.trim().is_empty() {
        for (name, _input, expected) in &vectors {
            assert!(content.contains(&format!("- {name}: {expected}")), "{name}\n{content}");
        }
    }
    let snapshot = fs::read_to_string(item_dir.join("files/snapshot.html")).unwrap_or_default();
    let item = fs::read_to_string(item_dir.join("item.json")).unwrap();
    let quiet_md = lib.export_quiet_markdown(&item_id, false).unwrap().markdown;
    let article_export = lib
        .article_markdown_for_export(&item_id, false, "zh-CN")
        .unwrap()
        .unwrap();
    for (label, text) in [
        ("content", &content),
        ("snapshot", &snapshot),
        ("item", &item),
        ("quiet", &quiet_md),
        ("article_export", &article_export),
    ] {
        assert!(!text.to_lowercase().contains("secret_r11_"), "{label} leaked: {text}");
    }
    assert_no_prefix_in_tree(&root, "SECRET_R11_");
    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    assert_no_prefix_in_tree(&exported.output_dir, "SECRET_R11_");
    let query = format!(
        "{:?}",
        lib.query(
            &fullfold_core::Filter::default(),
            fullfold_core::Sort::AddedDesc,
            0,
            20
        )
        .unwrap()
    );
    assert!(!query.to_lowercase().contains("secret_r11_"), "{query}");
    let search = format!("{:?}", lib.search_groups("SECRET_R11_", None, 20).unwrap());
    assert!(!search.to_lowercase().contains("secret_"), "{search}");
        if !content.trim().is_empty() {
    for keep in ["KEEP_NOEQ", "KEEP_ALLEQ", "KEEP_ENC_ONLY", "KEEP_ENC_EQ", "KEEP_U", "keep_outer"] {
            assert!(content.contains(keep), "expected preserved {keep}\n{content}");
        }
    }
}

#[test]
fn boundary_round12_public_tree_matrix_scrubs_fullwidth_nfkc_slash_whitespace_and_deep_budget() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let id = "6b2a736d000000000902d745";
    let clean = format!("https://www.xiaohongshu.com/explore/{id}");
    let deep = |value: &str, layers: usize| -> String {
        let mut out = String::new();
        for byte in value.bytes() {
            out.push('%');
            for _ in 1..layers {
                out.push_str("25");
            }
            out.push_str(&format!("{byte:02X}"));
        }
        out
    };
    let mut vectors: Vec<(String, String, String)> = Vec::new();
    let mut add = |name: &str, input: String, expected: String| {
        vectors.push((name.to_string(), input, expected));
    };
    let mut idx = 0usize;
    for ch in ['，', '。', '、', '！', '：', '）', '】', '》'] {
        idx += 1;
        add(
            &format!("FW_PATH_{idx}"),
            format!("{clean}{ch}foo?xsec_token=SECRET_R12_TR_FWP"),
            format!("{clean}{ch}foo"),
        );
        add(
            &format!("FW_QUERY_{idx}"),
            format!("{clean}?foo=1{ch}2&xsec_token=SECRET_R12_TR_FWQ"),
            format!("{clean}?foo=1{ch}2"),
        );
    }
    add(
        "FW_PORT",
        format!("https://www.xiaohongshu.com：443/explore/{id}?xsec_token=SECRET_R12_TR_FWCP"),
        format!("https://www.xiaohongshu.com：443/explore/{id}"),
    );
    add(
        "FW_BARE_PATH",
        format!("www.xiaohongshu.com/explore/{id}：foo?xsec_token=SECRET_R12_TR_FWBP"),
        format!("www.xiaohongshu.com/explore/{id}：foo"),
    );
    for (i, ch) in ['℀', '℁', '℅', '℆'].into_iter().enumerate() {
        add(
            &format!("NFKC_SLASH_HOST_{}", i + 1),
            format!("https://{ch}.xiaohongshu.com/explore/{id}?xsec_token=SECRET_R12_TR_2100"),
            format!("https://{ch}.xiaohongshu.com/explore/{id}"),
        );
    }
    let mut spaces = vec![0x00A0u32];
    spaces.extend(0x2000..=0x200A);
    spaces.extend([0x202F, 0x205F, 0x3000]);
    for cp in spaces {
        let ch = char::from_u32(cp).unwrap();
        add(
            &format!("UNICODE_WS_PATH_{cp:04X}"),
            format!("{clean}{ch}foo?xsec_token=SECRET_R12_TR_WS_P"),
            format!("{clean}{ch}foo"),
        );
        add(
            &format!("UNICODE_WS_QVAL_{cp:04X}"),
            format!("{clean}?foo={ch}&xsec_token=SECRET_R12_TR_WS_Q"),
            format!("{clean}?foo={ch}"),
        );
    }
    let long_host = format!("https://{}.example.com/page?xsec_token=KEEP_LONGHOST_R12", "a".repeat(2100));
    add("LONG_HOST_NONXHS", long_host.clone(), long_host);
    let deep_value = deep("KEEP_DEEPVAL", 100);
    add(
        "NONXHS_DEEP_100",
        format!("https://example.com/page?xsec_token={deep_value}"),
        format!("https://example.com/page?xsec_token={deep_value}"),
    );
    let foo_deep = deep("v", 100);
    add(
        "XHS_FOO_DEEP_100",
        format!("{clean}?foo={foo_deep}&xsec_token=SECRET_R12_TR_FOODEEP"),
        format!("{clean}?foo={foo_deep}"),
    );
    add(
        "XHS_KEY_DEEP_500_FOO",
        format!("{clean}?{}=SECRET_R12_TR_KEY500&foo=1", deep("xsec_token", 500)),
        format!("{clean}?foo=1"),
    );
    let nested_clean = deep(&clean, 50);
    add(
        "NONXHS_NEST_DEEP_U",
        format!("https://example.com/go?u={}&utm_source=keep_outer", deep(&format!("{clean}?xsec_token=SECRET_R12_TR_NEST"), 50)),
        format!("https://example.com/go?u={nested_clean}&utm_source=keep_outer"),
    );
    let body: String = vectors
        .iter()
        .map(|(name, input, _expected)| format!("- {name}: {input}"))
        .collect::<Vec<_>>()
        .join("\n");
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/boundary-r12".to_string(),
            title: "第十二轮边界".to_string(),
            site: "example.com".to_string(),
            excerpt: Some(body.clone()),
            ..Default::default()
        },
        note: body.clone(),
        article: Some(CaptureArticle {
            markdown: body.clone(),
            html: format!(
                "<!doctype html><html><body><pre>{body}</pre><a href=\"{clean}？xsec_token=SECRET_R12_TR_HTML_FWQ\">a</a><a href=\"https://℀.xiaohongshu.com/explore/{id}?xsec_token=SECRET_R12_TR_HTML_2100\">b</a><a href=\"https://example.com/page?xsec_token%3DKEEP_R12_HTML\">c</a></body></html>"
            ),
            text: body.clone(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let item_id = report.items[0].clone();
    let item_dir = item_dir_of(&root, &item_id);
    let content = fs::read_to_string(item_dir.join("files/content.md")).unwrap();
    if !content.trim().is_empty() {
        for (name, _input, expected) in &vectors {
            assert!(content.contains(&format!("- {name}: {expected}")), "{name}\n{content}");
        }
    }
    let snapshot = fs::read_to_string(item_dir.join("files/snapshot.html")).unwrap_or_default();
    let item = fs::read_to_string(item_dir.join("item.json")).unwrap();
    let quiet_md = lib.export_quiet_markdown(&item_id, false).unwrap().markdown;
    let article_export = lib
        .article_markdown_for_export(&item_id, false, "zh-CN")
        .unwrap()
        .unwrap();
    for (label, text) in [
        ("content", &content),
        ("snapshot", &snapshot),
        ("item", &item),
        ("quiet", &quiet_md),
        ("article_export", &article_export),
    ] {
        assert!(!text.to_lowercase().contains("secret_r12_"), "{label} leaked");
    }
    assert_no_prefix_in_tree(&root, "SECRET_R12_");
    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    assert_no_prefix_in_tree(&exported.output_dir, "SECRET_R12_");
    let query = format!(
        "{:?}",
        lib.query(
            &fullfold_core::Filter::default(),
            fullfold_core::Sort::AddedDesc,
            0,
            20
        )
        .unwrap()
    );
    assert!(!query.to_lowercase().contains("secret_r12_"), "{query}");
    let search = format!("{:?}", lib.search_groups("SECRET_R12_", None, 20).unwrap());
    assert!(!search.to_lowercase().contains("secret_"), "{search}");
        if !content.trim().is_empty() {
    for keep in ["KEEP_LONGHOST_R12", "NONXHS_DEEP_100:", "keep_outer", "foo=1"] {
            assert!(content.contains(keep), "expected preserved {keep}");
        }
    }
    if !snapshot.is_empty() {
        assert!(snapshot.contains("KEEP_R12_HTML"), "expected preserved HTML non-XHS token");
    }
    assert!(!content.contains("SECRET_R12_TR_HTML"), "html anchor leaked");
}

#[test]
fn boundary_round13_public_tree_matrix_scrubs_fullwidth_nfkc_prefixed_synth_slash_and_long_host() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let id = "6b2a736d000000000902d745";
    let clean = format!("https://www.xiaohongshu.com/explore/{id}");
    let mut vectors: Vec<(String, String, String)> = Vec::new();
    let mut add = |name: &str, input: String, expected: String| {
        vectors.push((name.to_string(), input, expected));
    };
    for (i, ch) in ['，', '。', '、', '！', '：', '）', '】', '》'].into_iter().enumerate() {
        add(
            &format!("FWQ_{}", i + 1),
            format!("{clean}{ch}foo？ｘｓｅｃ＿ｔｏｋｅｎ＝SECRET_R13_TR_FWQ"),
            format!("{clean}{ch}foo"),
        );
        add(
            &format!("FWQB_{}", i + 1),
            format!("{clean}?foo=1{ch}2＆xsec_token＝SECRET_R13_TR_FWQB"),
            format!("{clean}?foo=1{ch}2"),
        );
    }
    add(
        "FW_BOLD",
        format!("{clean}：foo？𝐱𝐬𝐞𝐜＿𝐭𝐨𝐤𝐞𝐧＝SECRET_R13_TR_BOLD"),
        format!("{clean}：foo"),
    );
    add(
        "FW_DOT_HOST",
        format!("https://www。xiaohongshu。com/explore/{id}?xsec_token=SECRET_R13_TR_FWDOT"),
        format!("https://www。xiaohongshu。com/explore/{id}"),
    );
    let keep_second = format!(
        "{clean}。https://example.com/path?utm_source=keep_second_r13&x=1"
    );
    add("KEEP_SECOND_UTM", keep_second.clone(), keep_second);
    let keep_prose = format!("{clean}。请点击?foo=1&utm_source=keep_prose_r13");
    add("KEEP_PROSE_UTM", keep_prose.clone(), keep_prose);
    for prefix in [
        "www℀", "foo℀", "www℁", "www℅", "www℆", "www-℀", "www.℀", "foo/℀",
    ] {
        let host = format!("{prefix}.xiaohongshu.com/explore/{id}");
        add(
            &format!("SYN_{prefix}"),
            format!("{host}?xsec_token=SECRET_R13_TR_SYN"),
            host,
        );
    }
    let nonxhs = "https://foo℀.example.com/page?utm_source=keep_nx_r13&xsec_token=KEEP_NX_R13";
    add("SYN_NONXHS_KEEP", nonxhs.to_string(), nonxhs.to_string());
    add(
        "SYN_EVIL",
        format!("https://evil℀.xiaohongshu.com/explore/{id}?utm_source=keep_ev_r13&xsec_token=SECRET_R13_TR_EV"),
        format!("https://evil℀.xiaohongshu.com/explore/{id}"),
    );
    let long_utf8 = format!(
        "https://{}.example.com/page?xsec_token=KEEP_LONGUTF8_R13",
        "é".repeat(1025)
    );
    add("LONG_UTF8_KEEP", long_utf8.clone(), long_utf8);
    let long_ascii = format!(
        "https://{}.example.com/page?xsec_token=KEEP_LONGASCII_R13",
        "a".repeat(2100)
    );
    add("LONG_ASCII_KEEP", long_ascii.clone(), long_ascii);
    let long_xhs = format!(
        "https://{}.xiaohongshu.com/explore/{id}?xsec_token=SECRET_R13_TR_LONGXHS",
        "a".repeat(2100)
    );
    add(
        "LONG_XHS",
        long_xhs,
        format!("https://{}.xiaohongshu.com/explore/{id}", "a".repeat(2100)),
    );
    let body: String = vectors
        .iter()
        .map(|(name, input, _expected)| format!("- {name}: {input}"))
        .collect::<Vec<_>>()
        .join("\n");
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/boundary-r13".to_string(),
            title: "第十三轮边界".to_string(),
            site: "example.com".to_string(),
            excerpt: Some(body.clone()),
            ..Default::default()
        },
        note: body.clone(),
        article: Some(CaptureArticle {
            markdown: body.clone(),
            html: format!(
                "<!doctype html><html><body><pre>{body}</pre><a href=\"{clean}：foo？ｘｓｅｃ＿ｔｏｋｅｎ＝SECRET_R13_TR_HTML_FWQ\">a</a><a href=\"www℀.xiaohongshu.com/explore/{id}?xsec_token=SECRET_R13_TR_HTML_SYN\">b</a><a href=\"https://example.com/page?xsec_token%3DKEEP_R13_HTML\">c</a></body></html>"
            ),
            text: body.clone(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let item_id = report.items[0].clone();
    let item_dir = item_dir_of(&root, &item_id);
    let content = fs::read_to_string(item_dir.join("files/content.md")).unwrap();
    if !content.trim().is_empty() {
        for (name, _input, expected) in &vectors {
            assert!(content.contains(&format!("- {name}: {expected}")), "{name}\n{content}");
        }
    }
    let snapshot = fs::read_to_string(item_dir.join("files/snapshot.html")).unwrap_or_default();
    let item = fs::read_to_string(item_dir.join("item.json")).unwrap();
    let quiet_md = lib.export_quiet_markdown(&item_id, false).unwrap().markdown;
    let article_export = lib
        .article_markdown_for_export(&item_id, false, "zh-CN")
        .unwrap()
        .unwrap();
    for (label, text) in [
        ("content", &content),
        ("snapshot", &snapshot),
        ("item", &item),
        ("quiet", &quiet_md),
        ("article_export", &article_export),
    ] {
        assert!(!text.to_lowercase().contains("secret_r13_"), "{label} leaked");
    }
    assert_no_prefix_in_tree(&root, "SECRET_R13_");
    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    assert_no_prefix_in_tree(&exported.output_dir, "SECRET_R13_");
    let query = format!(
        "{:?}",
        lib.query(
            &fullfold_core::Filter::default(),
            fullfold_core::Sort::AddedDesc,
            0,
            20
        )
        .unwrap()
    );
    assert!(!query.to_lowercase().contains("secret_r13_"), "{query}");
    let search = format!("{:?}", lib.search_groups("SECRET_R13_", None, 20).unwrap());
    assert!(!search.to_lowercase().contains("secret_"), "{search}");
    if !content.trim().is_empty() {
        for keep in [
            "KEEP_NX_R13",
            "KEEP_LONGUTF8_R13",
            "KEEP_LONGASCII_R13",
            "keep_second_r13",
            "keep_prose_r13",
        ] {
            assert!(content.contains(keep), "expected preserved {keep}");
        }
        assert!(snapshot.contains("KEEP_R13_HTML"), "expected preserved HTML non-XHS token");
    }
}

#[test]
fn boundary_round14_public_tree_matrix_scrubs_embedded_url_long_host_pct_and_bare_second_url() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let id = "6b2a736d000000000902d745";
    let clean = format!("https://www.xiaohongshu.com/explore/{id}");
    let mut vectors: Vec<(String, String, String)> = Vec::new();
    let mut add = |name: &str, input: String, expected: String| {
        vectors.push((name.to_string(), input, expected));
    };
    add(
        "PUNCT_QUERY_LINK",
        format!("{clean}：foo?link=https://example.com&xsec_token=SECRET_R14_TR_PQL"),
        format!("{clean}：foo?link=https://example.com"),
    );
    add(
        "PUNCT_QUERY_BARE",
        format!("{clean}：foo?link=www.xiaohongshu.com&xsec_token=SECRET_R14_TR_PQB"),
        format!("{clean}：foo?link=www.xiaohongshu.com"),
    );
    add(
        "PUNCT_PATH_EMBED",
        format!("{clean}：foo/https://example.com?xsec_token=SECRET_R14_TR_PPE"),
        format!("{clean}：foo/https://example.com"),
    );
    add(
        "PUNCT_MULTI",
        format!("{clean}：a！b?link=https://example.com&xsec_token=SECRET_R14_TR_MPL"),
        format!("{clean}：a！b?link=https://example.com"),
    );
    add(
        "PUNCT_FW_LINK",
        format!("{clean}：foo?link=ｈｔｔｐｓ：／／example.com&xsec_token=SECRET_R14_TR_FWL"),
        format!("{clean}：foo?link=ｈｔｔｐｓ：／／example.com"),
    );
    add(
        "PUNCT_TOKEN_BEFORE_LINK",
        format!("{clean}?foo=1：xsec_token=SECRET_R14_TR_TBLA&link=https://example.com&bar=1"),
        format!("{clean}?foo=1：&link=https://example.com&bar=1"),
    );
    add(
        "AUTH_PUNCT_DOUBLE",
        format!("https://www。。xiaohongshu.com/explore/{id}?xsec_token=SECRET_R14_TR_APD"),
        format!("https://www。。xiaohongshu.com/explore/{id}"),
    );
    let long_pct_host = format!("{}%2Ewww%2Exiaohongshu%2Ecom", "a".repeat(2050));
    add(
        "LONG_XHS_PCT",
        format!("https://{long_pct_host}/explore/{id}?xsec_token=SECRET_R14_TR_LPCT"),
        format!("https://{long_pct_host}/explore/{id}"),
    );
    let long_nonxhs = format!(
        "https://{}%2Eexample.com/page?xsec_token=KEEP_R14_LONGNX",
        "a".repeat(2050)
    );
    add("LONG_NONXHS_PCT", long_nonxhs.clone(), long_nonxhs);
    let long_bang = format!(
        "https://{}!.example.com/page?xsec_token=KEEP_R14_BANG",
        "é".repeat(1000)
    );
    add("LONG_UTF8_BANG", long_bang.clone(), long_bang);
    let fw_comma = format!(
        "https：//www，xiaohongshu，com/explore/{id}?xsec_token=KEEP_R14_FWCOMMA"
    );
    add("FW_SCHEME_COMMA", fw_comma.clone(), fw_comma);
    let second_bare = format!("{clean}。www.example.com/path?xsec_token=KEEP_R14_SECOND");
    add("BARE_SECOND_TOKEN", second_bare.clone(), second_bare);
    let second_semi = format!("{clean}；www.example.com/path?utm_source=keep_r14_semicolon");
    add("BARE_SECOND_SEMI", second_semi.clone(), second_semi);
    let body: String = vectors
        .iter()
        .map(|(name, input, _expected)| format!("- {name}: {input}"))
        .collect::<Vec<_>>()
        .join("\n");
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/boundary-r14".to_string(),
            title: "第十四轮边界".to_string(),
            site: "example.com".to_string(),
            excerpt: Some(body.clone()),
            ..Default::default()
        },
        note: body.clone(),
        article: Some(CaptureArticle {
            markdown: body.clone(),
            html: format!(
                "<!doctype html><html><body><pre>{body}</pre><a href=\"{clean}：foo?link=https://example.com&xsec_token=SECRET_R14_TR_HTML\">a</a><a href=\"www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_R14_TR_HTML_BARE\">b</a><a href=\"https://example.com/page?xsec_token%3DKEEP_R14_HTML\">c</a></body></html>"
            ),
            text: body.clone(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let item_id = report.items[0].clone();
    let item_dir = item_dir_of(&root, &item_id);
    let content = fs::read_to_string(item_dir.join("files/content.md")).unwrap();
    if !content.trim().is_empty() {
        for (name, _input, expected) in &vectors {
            assert!(content.contains(&format!("- {name}: {expected}")), "{name}\n{content}");
        }
    }
    let snapshot = fs::read_to_string(item_dir.join("files/snapshot.html")).unwrap_or_default();
    let item = fs::read_to_string(item_dir.join("item.json")).unwrap();
    let quiet_md = lib.export_quiet_markdown(&item_id, false).unwrap().markdown;
    let article_export = lib
        .article_markdown_for_export(&item_id, false, "zh-CN")
        .unwrap()
        .unwrap();
    for (label, text) in [
        ("content", &content),
        ("snapshot", &snapshot),
        ("item", &item),
        ("quiet", &quiet_md),
        ("article_export", &article_export),
    ] {
        assert!(!text.to_lowercase().contains("secret_r14_"), "{label} leaked");
    }
    assert_no_prefix_in_tree(&root, "SECRET_R14_");
    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    assert_no_prefix_in_tree(&exported.output_dir, "SECRET_R14_");
    let query = format!(
        "{:?}",
        lib.query(
            &fullfold_core::Filter::default(),
            fullfold_core::Sort::AddedDesc,
            0,
            20
        )
        .unwrap()
    );
    assert!(!query.to_lowercase().contains("secret_r14_"), "{query}");
    let search = format!("{:?}", lib.search_groups("SECRET_R14_", None, 20).unwrap());
    assert!(!search.to_lowercase().contains("secret_"), "{search}");
    if !content.trim().is_empty() {
        for keep in [
            "KEEP_R14_LONGNX",
            "KEEP_R14_BANG",
            "KEEP_R14_FWCOMMA",
            "KEEP_R14_SECOND",
            "keep_r14_semicolon",
        ] {
            assert!(content.contains(keep), "expected preserved {keep}");
        }
        assert!(snapshot.contains("KEEP_R14_HTML"), "expected preserved HTML non-XHS token");
    }
}

#[test]
fn boundary_round15_public_tree_matrix_scrubs_embedded_context_bare_xhs_fallback_css_port_and_preserves_idn() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let id = "6b2a736d000000000902d745";
    let clean = format!("https://www.xiaohongshu.com/explore/{id}");
    let deep = |value: &str, layers: usize| -> String {
        let mut out = String::new();
        for byte in value.bytes() {
            out.push('%');
            for _ in 1..layers {
                out.push_str("25");
            }
            out.push_str(&format!("{byte:02X}"));
        }
        out
    };
    let scrub = fullfold_core::sanitize_public_text;
    let long_host = format!("{}%2Exiaohongshu.com%3A443", "a".repeat(2050));
    let mut vectors: Vec<(String, String, String)> = Vec::new();
    let mut add = |name: &str, input: String, expected: String| {
        vectors.push((name.to_string(), input, expected));
    };
    add(
        "Q_SCHEME_PATH",
        format!("{clean}/x?foo=：https://example.com&xsec_token=SECRET_R15_QB1"),
        format!("{clean}/x?foo=：https://example.com"),
    );
    add(
        "Q_SCHEME_QUERY",
        format!("{clean}?foo=：https://example.com&xsec_token=SECRET_R15_QB2"),
        format!("{clean}?foo=：https://example.com"),
    );
    add(
        "Q_SCHEME_BARE",
        format!("{clean}?foo=：www.example.com&xsec_token=SECRET_R15_QB3"),
        format!("{clean}?foo=：www.example.com"),
    );
    add(
        "PATH_SCHEME",
        format!("{clean}：https://example.com?xsec_token=SECRET_R15_QB4"),
        format!("{clean}：https://example.com"),
    );
    add(
        "PATH_SCHEME_AMP",
        format!("{clean}：https://example.com&xsec_token=SECRET_R15_QB5"),
        format!("{clean}：https://example.com"),
    );
    add(
        "PATH_BARE",
        format!("{clean}：www.example.com?xsec_token=SECRET_R15_QB6"),
        format!("{clean}：www.example.com"),
    );
    add(
        "PATH_FW_SCHEME",
        format!("{clean}：ｈｔｔｐｓ：／／example.com?xsec_token=SECRET_R15_QB7"),
        format!("{clean}：ｈｔｔｐｓ：／／example.com"),
    );
    add(
        "PATH_ENT_SCHEME",
        format!("{clean}：https&#58;//example.com?xsec_token=SECRET_R15_QB8"),
        format!("{clean}：https&#58;//example.com"),
    );
    add(
        "PATH_PCT_SCHEME",
        format!("{clean}：https%3A%2F%2Fexample.com?xsec_token=SECRET_R15_QB9"),
        format!("{clean}：https%3A%2F%2Fexample.com"),
    );
    add(
        "Q_SCHEME_SPACE",
        format!("{clean}?foo=：https://example.com &xsec_token=SECRET_R15_QB10"),
        format!("{clean}?foo=：https://example.com "),
    );
    add(
        "Q_SCHEME_COMMA",
        format!("{clean}?foo=：https://example.com，xsec_token=SECRET_R15_QB11"),
        format!("{clean}?foo=：https://example.com，"),
    );
    add(
        "Q_SCHEME_HASH",
        format!("{clean}?foo=：https://example.com#xsec_token=SECRET_R15_QB12"),
        format!("{clean}?foo=：https://example.com"),
    );
    add(
        "LONG_PCT_PORT",
        format!("https://{long_host}/explore/{id}?xsec_token=SECRET_R15_LPP"),
        format!("https://{long_host}/explore/{id}"),
    );
    add(
        "LONG_NONXHS_PORT",
        format!("https://{}%2Eexample.com%3A443/page?xsec_token=KEEP_R15_LONGNX", "a".repeat(2050)),
        format!("https://{}%2Eexample.com%3A443/page?xsec_token=KEEP_R15_LONGNX", "a".repeat(2050)),
    );
    add(
        "SECOND_IDN",
        format!("{clean}。例え.com/path?xsec_token=KEEP_R15_IDN"),
        format!("{clean}。例え.com/path?xsec_token=KEEP_R15_IDN"),
    );
    add(
        "SECOND_LOCALHOST",
        format!("{clean}。localhost/path?xsec_token=KEEP_R15_LOCAL"),
        format!("{clean}。localhost/path?xsec_token=KEEP_R15_LOCAL"),
    );
    add(
        "SECOND_CJK",
        format!("{clean}。小红书.com/path?xsec_token=KEEP_R15_CJK"),
        format!("{clean}。小红书.com/path?xsec_token=KEEP_R15_CJK"),
    );
    add(
        "SECOND_INTRAWEB",
        format!("{clean}。intranet/path?xsec_token=KEEP_R15_INTRANET"),
        format!("{clean}。intranet/path?xsec_token=KEEP_R15_INTRANET"),
    );
    add(
        "SECOND_BARE_XHS",
        format!("{clean}。www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_R15_QD1"),
        format!("{clean}。www.xiaohongshu.com/explore/{id}"),
    );
    add(
        "SECOND_FW_XHS",
        format!("{clean}。ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/{id}?xsec_token=SECRET_R15_QD2"),
        format!("{clean}。ｗｗｗ．ｘｉａｏｈｏｎｇｓｈｕ．ｃｏｍ/explore/{id}"),
    );
    let css_normal = [
        (format!("{clean}\\3f xsec_token=SECRET_R15_C1&foo=1"), format!("{clean}\\3f foo=1")),
        (format!("{clean}\\00003f xsec_token=SECRET_R15_C2&foo=1"), format!("{clean}\\00003f foo=1")),
        (format!("{clean}\\00003fxsec_token=SECRET_R15_C3&foo=1"), format!("{clean}\\00003ffoo=1")),
        (format!("{clean}\\25 3F xsec_token=SECRET_R15_C4&foo=1"), format!("{clean}\\25 3F foo=1")),
        (
            format!("https\\3a \\2f \\2f www.xiaohongshu.com\\2f explore\\2f {id}\\3f xsec_token=SECRET_R15_C5&foo=1"),
            format!("https\\3a \\2f \\2f www.xiaohongshu.com\\2f explore\\2f {id}\\3f foo=1"),
        ),
        (format!("{clean}\\3a xsec_token=SECRET_R15_C6&foo=1"), format!("{clean}\\3a &foo=1")),
        (format!("{clean}\\u003fxsec_token=SECRET_R15_C7&foo=1"), format!("{clean}\\u003ffoo=1")),
        (format!("{clean}?foo=1\\u0026xsec_token=SECRET_R15_C8"), format!("{clean}?foo=1")),
        (format!("{clean}%EF%BC%9Fxsec_token=SECRET_R15_C9&foo=1"), format!("{clean}%EF%BC%9Ffoo=1")),
        (
            format!("{clean}%EF%BC%9Fxsec_token%EF%BC%9DSECRET_R15_C10&foo=1"),
            format!("{clean}%EF%BC%9Ffoo=1"),
        ),
        (
            format!("background\\3a url({clean}\\3f xsec_token=SECRET_R15_C11&foo=1)"),
            format!("background\\3a url({clean}\\3f foo=1)"),
        ),
    ];
    for (input, expected) in &css_normal {
        let out = scrub(input);
        assert_eq!(&out, expected);
        assert!(!out.contains("SECRET_R15_"));
    }
    let fallback_forms = [
        format!("{clean}\\3f xsec_token=SECRET_R15_FB1&foo=1"),
        format!("{clean}\\00003f xsec_token=SECRET_R15_FB2&foo=1"),
        format!("{clean}\\00003fxsec_token=SECRET_R15_FB3&foo=1"),
        format!("{clean}\\25 3F xsec_token=SECRET_R15_FB4&foo=1"),
        format!("https\\3a \\2f \\2f www.xiaohongshu.com\\2f explore\\2f {id}\\3f xsec_token=SECRET_R15_FB5&foo=1"),
        format!("{clean}\\3a xsec_token=SECRET_R15_FB6&foo=1"),
        format!("{clean}\\u003fxsec_token=SECRET_R15_FB7&foo=1"),
        format!("{clean}?foo=1\\u0026xsec_token=SECRET_R15_FB8"),
        format!("{clean}%EF%BC%9Fxsec_token=SECRET_R15_FB9&foo=1"),
        format!("{clean}%EF%BC%9Fxsec_token%EF%BC%9DSECRET_R15_FB10&foo=1"),
        format!("background\\3a url({clean}\\3f xsec_token=SECRET_R15_FB11&foo=1)"),
    ];
    let fallback_line = format!(
        "keep https://example.com/page?{}=KEEP_R15_OVER {}",
        deep("xsec_token", 3000),
        fallback_forms.join(" ")
    );
    let fallback_out = scrub(&fallback_line);
    assert!(!fallback_out.to_lowercase().contains("secret_r15_"));
    if !fallback_out.is_empty() {
        assert!(fallback_out.contains("KEEP_R15_OVER"), "{fallback_out}");
        assert!(fallback_out.contains("foo=1"), "{fallback_out}");
        assert_eq!(scrub(&fallback_out), fallback_out);
    }
    assert!(!scrub(&format!("{clean}\\25 3F xsec_token=SECRET_R15_ONLY")).contains("SECRET_R15_"));
    let old_snapshot = format!("{clean}0003f xsec_token=SECRET_R15_OLDCSS");
    let old_clean = fullfold_core::sanitize_public_snapshot_html(&old_snapshot);
    assert!(!old_clean.contains("SECRET_R15_"), "{old_clean}");
    if !old_clean.is_empty() {
        assert!(old_clean.contains("0003f"));
    }

    let body: String = vectors
        .iter()
        .map(|(name, input, _expected)| format!("- {name}: {input}"))
        .collect::<Vec<_>>()
        .join("\n");
    let nul_css = format!("{clean}\0{} xsec_token=SECRET_R15_TREE_CSS\n", "0003f");
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/boundary-r15".to_string(),
            title: "第十五轮边界".to_string(),
            site: "example.com".to_string(),
            excerpt: Some(body.clone()),
            ..Default::default()
        },
        note: format!("{body}\n{nul_css}"),
        article: Some(CaptureArticle {
            markdown: format!("{body}\n{nul_css}"),
            html: format!(
                "<!doctype html><html><body><pre>{body}\n{}</pre><a href=\"{clean}：https://example.com?xsec_token=SECRET_R15_HTML\">a</a><a href=\"{clean}。www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_R15_HTML_BARE\">b</a><a href=\"https://example.com/page?xsec_token=KEEP_R15_HTML\">c</a></body></html>",
                null_css_escaped(&nul_css)
            ),
            text: body.clone(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let item_id = report.items[0].clone();
    let item_dir = item_dir_of(&root, &item_id);
    let content_bytes = fs::read(item_dir.join("files/content.md")).unwrap();
    let content_lossy = String::from_utf8_lossy(&content_bytes);
    let snapshot = fs::read_to_string(item_dir.join("files/snapshot.html")).unwrap_or_default();
    let item = fs::read_to_string(item_dir.join("item.json")).unwrap_or_default();
    let quiet_md = lib.export_quiet_markdown(&item_id, false).unwrap().markdown;
    let article_export = lib
        .article_markdown_for_export(&item_id, false, "zh-CN")
        .unwrap()
        .unwrap();
    let texts: [(&str, &str); 5] = [
        ("content", content_lossy.as_ref()),
        ("snapshot", snapshot.as_str()),
        ("item", item.as_str()),
        ("quiet", quiet_md.as_str()),
        ("article_export", article_export.as_str()),
    ];
    for (label, text) in texts {
        assert!(
            !text.to_lowercase().contains("secret_r15_"),
            "{label} leaked: {text}"
        );
    }
    assert_no_prefix_in_tree(&root, "SECRET_R15_");
    if !content_lossy.trim().is_empty() {
        for keep in [
            "KEEP_R15_IDN",
            "KEEP_R15_LOCAL",
            "KEEP_R15_CJK",
            "KEEP_R15_INTRANET",
            "KEEP_R15_LONGNX",
        ] {
            assert!(content_lossy.contains(keep), "expected preserved {keep}");
        }
    }
    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    assert_no_prefix_in_tree(&exported.output_dir, "SECRET_R15_");
    let query = format!(
        "{:?}",
        lib.query(
            &fullfold_core::Filter::default(),
            fullfold_core::Sort::AddedDesc,
            0,
            20
        )
        .unwrap()
    );
    assert!(!query.to_lowercase().contains("secret_r15_"), "{query}");
    if !content_lossy.trim().is_empty() {
        assert!(query.contains("KEEP_R15_IDN"), "expected preserved IDN token visible in query");
    }
    let search = format!("{:?}", lib.search_groups("SECRET_R15_", None, 20).unwrap());
    assert!(!search.to_lowercase().contains("secret_r15_"), "{search}");
}

#[test]
fn boundary_round16_public_tree_matrix_converges_deep_fallback_preserves_second_non_xhs_tokens_and_idn() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("library");
    let lib = Fullfold::open(&root).unwrap();
    let id = "6b2a736d000000000902d745";
    let clean = format!("https://www.xiaohongshu.com/explore/{id}");
    let deep = |value: &str, layers: usize| -> String {
        let mut out = String::new();
        for byte in value.bytes() {
            out.push('%');
            for _ in 1..layers {
                out.push_str("25");
            }
            out.push_str(&format!("{byte:02X}"));
        }
        out
    };
    let fullwidth = |value: &str| -> String {
        value
            .chars()
            .map(|c| {
                if ('!'..='~').contains(&c) {
                    char::from_u32(c as u32 + 0xfee0).unwrap()
                } else {
                    c
                }
            })
            .collect()
    };
    let scrub = fullfold_core::sanitize_public_text;
    let mut vectors: Vec<(String, String, String)> = Vec::new();
    let mut add = |name: &str, input: String, expected: String| {
        vectors.push((name.to_string(), input, expected));
    };
    add(
        "QP_FW_DOT_NX",
        format!("{clean}?foo=1。https://example.com/path?xsec_token=KEEP_R16_QNX"),
        format!("{clean}?foo=1。https://example.com/path?xsec_token=KEEP_R16_QNX"),
    );
    add(
        "QP_FW_COMMA_PROSE_UTM",
        format!("{clean}?foo=1，请点击?foo=1&utm_source=keep_R16_PROSE"),
        format!("{clean}?foo=1，请点击?foo=1&utm_source=keep_R16_PROSE"),
    );
    add(
        "QP_FW_DOT_XHS",
        format!("{clean}?foo=1。https://www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_R16_QX"),
        format!("{clean}?foo=1。https://www.xiaohongshu.com/explore/{id}"),
    );
    add(
        "FRAG_FW_DOT_NX",
        format!("{clean}#frag。https://example.com/path?xsec_token=KEEP_R16_FRAG"),
        format!("{clean}#frag。https://example.com/path?xsec_token=KEEP_R16_FRAG"),
    );
    add(
        "FRAG_FW_SEMI_XHS",
        format!("{clean}#frag；https://www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_R16_FRAGX"),
        format!("{clean}#frag；https://www.xiaohongshu.com/explore/{id}"),
    );
    add(
        "PATH_FW_DOT_NX",
        format!("{clean}。https://example.com/path?xsec_token=KEEP_R16_PATH"),
        format!("{clean}。https://example.com/path?xsec_token=KEEP_R16_PATH"),
    );
    add(
        "Q_EMBED_UTM",
        format!("{clean}?foo=：https://example.com&utm_source=keep_R16_QE&xsec_token=SECRET_R16_QE"),
        format!("{clean}?foo=：https://example.com&utm_source=keep_R16_QE"),
    );
    add(
        "Q_EMBED_UTM_BEFORE",
        format!("{clean}?utm_source=keep_R16_QB&foo=https://example.com&xsec_token=SECRET_R16_QB"),
        format!("{clean}?utm_source=keep_R16_QB&foo=https://example.com"),
    );
    add(
        "PATH_EMBED_UTM",
        format!("{clean}：https://example.com&utm_source=keep_R16_PE"),
        format!("{clean}：https://example.com&utm_source=keep_R16_PE"),
    );
    add(
        "PATH_COLON_SPACE_KEEP",
        format!("{clean}： foo https://example.com?xsec_token=KEEP_R16_PC1"),
        format!("{clean}： foo https://example.com?xsec_token=KEEP_R16_PC1"),
    );
    add(
        "PATH_COLON_SPACE_XHS",
        format!("{clean}： foo https://www.xiaohongshu.com/explore/{id}?xsec_token=SECRET_R16_PC2"),
        format!("{clean}： foo https://www.xiaohongshu.com/explore/{id}"),
    );
    add(
        "IDN_CN",
        format!("{clean}。例え.中国/path?xsec_token=KEEP_R16_CN"),
        format!("{clean}。例え.中国/path?xsec_token=KEEP_R16_CN"),
    );
    add(
        "IDN_CO",
        format!("{clean}。例子.公司/path?xsec_token=KEEP_R16_CO"),
        format!("{clean}。例子.公司/path?xsec_token=KEEP_R16_CO"),
    );
    add(
        "IDN_NET",
        format!("{clean}。测试.网络/path?xsec_token=KEEP_R16_NET"),
        format!("{clean}。测试.网络/path?xsec_token=KEEP_R16_NET"),
    );
    add(
        "IDN_WWW_CN",
        format!("{clean}。www.中国/path?xsec_token=KEEP_R16_WWW_CN"),
        format!("{clean}。www.中国/path?xsec_token=KEEP_R16_WWW_CN"),
    );
    add(
        "IDN_SLD_CN",
        format!("{clean}。foo.中国/path?xsec_token=KEEP_R16_SLD_CN"),
        format!("{clean}。foo.中国/path?xsec_token=KEEP_R16_SLD_CN"),
    );
    add(
        "IDN_DE",
        format!("{clean}。münchen.de/path?xsec_token=KEEP_R16_DE"),
        format!("{clean}。münchen.de/path?xsec_token=KEEP_R16_DE"),
    );
    add(
        "IDN_UTM",
        format!("{clean}。测试.网络/path?utm_source=keep_R16_IDN_UTM"),
        format!("{clean}。测试.网络/path?utm_source=keep_R16_IDN_UTM"),
    );
    add(
        "LOCAL_QUERY",
        format!("{clean}。localhost?xsec_token=KEEP_R16_LOCALQ"),
        format!("{clean}。localhost?xsec_token=KEEP_R16_LOCALQ"),
    );
    add(
        "LOCAL_QUERY2",
        format!("{clean}。localhost?foo=1&xsec_token=KEEP_R16_LOCALQ2"),
        format!("{clean}。localhost?foo=1&xsec_token=KEEP_R16_LOCALQ2"),
    );
    add(
        "INTRANET_QUERY",
        format!("{clean}。intranet?xsec_token=KEEP_R16_INTRANETQ"),
        format!("{clean}。intranet?xsec_token=KEEP_R16_INTRANETQ"),
    );
    add(
        "LOCAL_SLASH",
        format!("{clean}。localhost/path?xsec_token=KEEP_R16_LOCALPATH"),
        format!("{clean}。localhost/path?xsec_token=KEEP_R16_LOCALPATH"),
    );
    add(
        "PATH_PROSE_UTM",
        format!("{clean}。请点击?foo=1&utm_source=keep_R16_PATH_PROSE"),
        format!("{clean}。请点击?foo=1&utm_source=keep_R16_PATH_PROSE"),
    );
    add(
        "PROSE_TOKEN_SCRUBBED",
        format!("{clean}?foo=1。请点击?foo=1&xsec_token=SECRET_R16_PROSE_TOKEN"),
        format!("{clean}?foo=1。请点击?foo=1"),
    );
    for (name, input, expected) in &vectors {
        let out = scrub(input);
        if !out.is_empty() {
            assert_eq!(&out, expected, "{name}");
        }
        assert!(!out.to_lowercase().contains("secret_r16_"), "{name}: {out}");
    }
    let foo_out = scrub(&format!("{clean}。foo?xsec_token=SECRET_R16_FOO"));
    assert!(!foo_out.to_lowercase().contains("secret_r16_foo"), "{foo_out}");

    let mut fallback_forms: Vec<String> = Vec::new();
    for layers in [12usize, 13, 14, 20, 50, 100] {
        fallback_forms.push(format!(
            "{clean}{}",
            deep(&format!("?xsec_token=SECRET_R16_PCT{layers}"), layers)
        ));
        fallback_forms.push(format!(
            "{clean}{}",
            deep(
                &fullwidth(&format!("?xsec_token=SECRET_R16_FW{layers}")),
                layers
            )
        ));
    }
    for layers in [13usize, 14, 20, 50, 100] {
        fallback_forms.push(format!(
            "{clean}{}xsec_token{}SECRET_R16_MIX{layers}",
            deep("?", layers),
            deep("=", layers)
        ));
        fallback_forms.push(format!(
            "{clean}{}#63;xsec_token=SECRET_R16_ENT{layers}&foo=1",
            "&amp;".repeat(layers)
        ));
    }
    fallback_forms.push(format!(
        "{clean}?foo=1。https://example.com/path?xsec_token=KEEP_R16_FB_QNX"
    ));
    fallback_forms.push(format!(
        "{clean}?foo=1。请点击?foo=1&utm_source=keep_R16_FB_UTM"
    ));
    fallback_forms.push(format!(
        "{clean}。例え.中国/path?xsec_token=KEEP_R16_FB_IDN"
    ));
    fallback_forms.push(format!(
        "{clean}。localhost?xsec_token=KEEP_R16_FB_LOCAL"
    ));
    fallback_forms.push(format!(
        "{clean}： foo https://example.com?xsec_token=KEEP_R16_FB_PC1"
    ));
    let fallback_line = format!(
        "https://example.com/page?{}=KEEP_R16_OVER {}",
        deep("xsec_token", 3000),
        fallback_forms.join(" ")
    );
    let fallback_out = scrub(&fallback_line);
    assert!(
        !fallback_out.to_lowercase().contains("secret_r16_"),
        "{fallback_out}"
    );
    if !fallback_out.is_empty() {
        for keep in [
            "KEEP_R16_OVER",
            "KEEP_R16_FB_QNX",
            "keep_R16_FB_UTM",
            "KEEP_R16_FB_IDN",
            "KEEP_R16_FB_LOCAL",
            "KEEP_R16_FB_PC1",
        ] {
            assert!(fallback_out.contains(keep), "expected fallback keep {keep}");
        }
        assert_eq!(
            fallback_out.matches(&clean).count(),
            fallback_forms.len(),
            "fallback chunks unexpectedly dropped"
        );
    }
    let hard_form = format!(
        "{clean}{}SECRET_R16_HARD{}",
        deep("?xsec_token=", 13),
        "Z".repeat(33000)
    );
    let hard_line = format!(
        "KEEP_R16_FC_BEFORE {hard_form} {clean}\\3f xsec_token=SECRET_R16_FC_AFTER&foo=1"
    );
    let hard_out = scrub(&hard_line);
    assert!(
        !hard_out.to_lowercase().contains("secret_r16_"),
        "{hard_out}"
    );
    if !hard_out.is_empty() {
        assert!(hard_out.contains("KEEP_R16_FC_BEFORE"), "{hard_out}");
        assert!(hard_out.contains("foo=1"), "{hard_out}");
    }

    let body: String = vectors
        .iter()
        .map(|(name, input, _expected)| format!("- {name}: {input}"))
        .collect::<Vec<_>>()
        .join("\n");
    let tree_fallback = format!(
        "{clean}?foo=1。https://example.com/path?xsec_token=KEEP_R16_TREE_QNX {clean}。例え.中国/path?xsec_token=KEEP_R16_TREE_CN {clean}?foo=1。请点击?foo=1&utm_source=keep_R16_TREE_UTM {clean}{}xsec_token{}SECRET_R16_TREE_MIX13 {clean}{} https://example.com/page?{}=KEEP_R16_TREE_OVER",
        deep("?", 13),
        deep("=", 13),
        deep("?xsec_token=SECRET_R16_TREE_PCT13", 13),
        deep("xsec_token", 3000),
    );
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/boundary-r16".to_string(),
            title: "第十六轮边界".to_string(),
            site: "example.com".to_string(),
            excerpt: Some(body.clone()),
            ..Default::default()
        },
        note: format!("{body}\n{tree_fallback}"),
        article: Some(CaptureArticle {
            markdown: format!("{body}\n{tree_fallback}"),
            html: format!(
                "<!doctype html><html><body><pre>{body}\n{tree_fallback}</pre><a href=\"{clean}?foo=1。https://example.com/path?xsec_token=KEEP_R16_TREE_HTML_QNX\">a</a></body></html>"
            ),
            text: body.clone(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let report = lib.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(report.accepted, 1);
    let item_id = report.items[0].clone();
    let item_dir = item_dir_of(&root, &item_id);
    let content_bytes = fs::read(item_dir.join("files/content.md")).unwrap();
    let content_lossy = String::from_utf8_lossy(&content_bytes);
    let snapshot = fs::read_to_string(item_dir.join("files/snapshot.html")).unwrap_or_default();
    let item = fs::read_to_string(item_dir.join("item.json")).unwrap_or_default();
    let quiet_md = lib.export_quiet_markdown(&item_id, false).unwrap().markdown;
    let article_export = lib
        .article_markdown_for_export(&item_id, false, "zh-CN")
        .unwrap()
        .unwrap();
    let texts: [(&str, &str); 5] = [
        ("content", content_lossy.as_ref()),
        ("snapshot", snapshot.as_str()),
        ("item", item.as_str()),
        ("quiet", quiet_md.as_str()),
        ("article_export", article_export.as_str()),
    ];
    for (label, text) in texts {
        assert!(
            !text.to_lowercase().contains("secret_r16_"),
            "{label} leaked: {text}"
        );
        if !content_lossy.trim().is_empty() {
            assert!(text.contains("KEEP_R16_QNX"), "{label} lost QNX keep: {text}");
            assert!(text.contains("KEEP_R16_CN"), "{label} lost CN keep: {text}");
            assert!(
                text.contains("KEEP_R16_TREE_QNX"),
                "{label} lost tree QNX keep: {text}"
            );
            assert!(
                text.contains("KEEP_R16_TREE_CN"),
                "{label} lost tree CN keep: {text}"
            );
        }
    }
    assert_no_prefix_in_tree(&root, "SECRET_R16_");
    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    assert_no_prefix_in_tree(&exported.output_dir, "SECRET_R16_");
    let query = format!(
        "{:?}",
        lib.query(
            &fullfold_core::Filter::default(),
            fullfold_core::Sort::AddedDesc,
            0,
            20
        )
        .unwrap()
    );
    assert!(!query.to_lowercase().contains("secret_r16_"), "{query}");
    if !content_lossy.trim().is_empty() {
        assert!(query.contains("KEEP_R16_QNX"), "expected QNX query keep");
        assert!(query.contains("KEEP_R16_CN"), "expected CN query keep");
    }
    let search = format!("{:?}", lib.search_groups("SECRET_R16_", None, 20).unwrap());
    assert!(!search.to_lowercase().contains("secret_r16_"), "{search}");
}


fn r17_percent_decode_once(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| -> Option<u8> {
                match b {
                    b'0'..=b'9' => Some(b - b'0'),
                    b'a'..=b'f' => Some(b - b'a' + 10),
                    b'A'..=b'F' => Some(b - b'A' + 10),
                    _ => None,
                }
            };
            if let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn r17_fill_chunk(base: &str, target_bytes: usize, pad: char) -> String {
    let mut out = base.to_string();
    while out.len() + pad.len_utf8() <= target_bytes {
        out.push(pad);
    }
    while out.len() < target_bytes {
        out.push('a');
    }
    assert_eq!(out.len(), target_bytes);
    out
}

#[test]
fn boundary_round17_fullwidth_query_hostlike_and_fallback_residual_fail_closed() {
    let id = "6b2a736d000000000902d745";
    let clean = format!("https://www.xiaohongshu.com/explore/{id}");
    let deep = |value: &str, layers: usize| -> String {
        let bytes = value.as_bytes();
        let mut out = String::new();
        for &b in bytes {
            out.push('%');
            for _ in 1..layers {
                out.push_str("25");
            }
            use std::fmt::Write as _;
            let _ = write!(&mut out, "{b:02X}");
        }
        out
    };
    let project = fullfold_core::project_public_text;
    let debug_text = |value: &str| format!("{:?}", project(value));
    let assert_no_secret = |value: &str, label: &str| {
        let text = debug_text(value);
        assert!(!text.contains("SECRET_R17"), "{label} leaked: {text}");
        let safe = fullfold_core::sanitize_public_text(value);
        assert!(!safe.contains("SECRET_R17"), "{label} legacy leak: {safe}");
        let mut peeled = safe.clone();
        for _ in 0..80 {
            let next = r17_percent_decode_once(&peeled);
            if next == peeled {
                break;
            }
            peeled = next;
        }
        assert!(!peeled.contains("SECRET_R17"), "{label} decoded leak: {peeled}");
    };

    // 全角句末标点后的敏感参数：解析失败时整字段隔离，绝不保留 raw secret。
    for punct in ["。", "！", "）"] {
        for key in ["xsec_token", "xsec_source"] {
            for input in [
                format!("{clean}?foo=1{punct}{key}=SECRET_R17_Q"),
                format!("{clean}?foo=1{punct}注意{key}=SECRET_R17_Q2"),
                format!("{clean}?foo=1{punct}a={key}=SECRET_R17_Q3"),
            ] {
                assert_no_secret(&input, "fullwidth query");
            }
        }
    }
    for input in [
        format!("{clean}?foo=1。xsec_token=SECRET_R17_Q4&bar=1"),
        format!("{clean}/x?foo=1。xsec_token=SECRET_R17_Q5"),
        format!("{clean}#x?foo=1。xsec_token=SECRET_R17_Q6"),
    ] {
        assert_no_secret(&input, "fullwidth fragment/path");
        let out = fullfold_core::sanitize_public_text(&input);
        if !out.is_empty() {
            assert!(!out.contains("xsec_token=") || project(&input).is_quarantined());
        }
    }

    // 普通词/中文粘连域名不再被当作安全第二主机；无法确认安全时隔离。
    for word in ["test", "notes", "abcd", "foo1"] {
        for input in [
            format!("{clean}。{word}?xsec_token=SECRET_R17_W"),
            format!("{clean}?foo=1。{word}?xsec_token=SECRET_R17_WQ"),
        ] {
            assert_no_secret(&input, "ambiguous host");
            if let fullfold_core::PublicText::Safe(out) = project(&input) {
                assert!(!out.contains("xsec_token="), "unresolved token: {out}");
            }
        }
    }
    let cn_glued = format!("{clean}。请看example.com?xsec_token=SECRET_R17_CN");
    assert_no_secret(&cn_glued, "glued CJK host");
    if let fullfold_core::PublicText::Safe(out) = project(&cn_glued) {
        assert!(!out.contains("xsec_token="), "unresolved token: {out}");
    }
    // 明确可解析的非小红书标准主机保持安全清洗；不安全/歧义主机隔离。
    for keep_input in [
        format!("{clean}。localhost?xsec_token=KEEP_R17_LOCAL"),
        format!("{clean}。https://example.com/path?xsec_token=KEEP_R17_QNX"),
    ] {
        assert_no_secret(&keep_input, "explicit host");
    }
    // 明确非小红书标准主机上的旧参数按兼容约定可保留（无 XHS 隐私泄漏）。
    let explicit_keep = format!("{clean}： https://example.com?xsec_token=KEEP_R17_QC7");
    let explicit_out = fullfold_core::sanitize_public_text(&explicit_keep);
    assert!(!explicit_out.contains("SECRET_R17"), "{explicit_out}");

    // 固定预算之外的深层/分块编码：必须隔离。
    let prefix = format!(
        "https://example.com/page?{}=KEEP_R17_OVER",
        deep("xsec_token", 3000)
    );
    let small_cases = [
        format!("{clean}?foo=1。xsec_token=SECRET_R17_FB1"),
        format!("{clean}?foo=1！xsec_token=SECRET_R17_FB2"),
        format!("{clean}?foo=1）xsec_source=SECRET_R17_FB3"),
        format!("{clean}。test?xsec_token=SECRET_R17_FB4"),
    ];
    let fb_line = format!("{prefix} {}", small_cases.join(" "));
    assert!(project(&fb_line).is_quarantined(), "deep prefix must quarantine");
    assert_no_secret(&fb_line, "fallback line");

    let make_encoded = |name: &str, layers: usize, target: usize, pad: char| -> String {
        let payload = format!("{clean}?foo=1&xsec_token=SECRET_R17_{name}&bar=1");
        let enc = deep(&payload, layers);
        r17_fill_chunk(&enc, target, pad)
    };
    for (name, chunk) in [
        ("B32769", make_encoded("B32769", 50, 32769, 'a')),
        ("SMALL129", make_encoded("SMALL129", 129, 32000, '7')),
        ("SMALL130", make_encoded("SMALL130", 130, 32000, 'a')),
        ("LARGE13", make_encoded("LARGE13", 13, 32769, 'a')),
    ] {
        let line = format!("{prefix} {chunk}");
        assert!(project(&line).is_quarantined(), "case {name} must quarantine");
        assert_no_secret(&line, name);
    }
    let lit_chunk = r17_fill_chunk(
        &format!("{}SECRET_R17_LIT", deep(&format!("{clean}?xsec_token="), 13)),
        32769,
        'a',
    );
    let lit_line = format!("{prefix} {lit_chunk}");
    assert!(project(&lit_line).is_quarantined(), "literal chunk must quarantine");
    assert_no_secret(&lit_line, "literal chunk");
    let multi_line = format!(
        "{prefix} {} SAFE_R17_MID {} {} TAIL_R17_END",
        make_encoded("MULTI_A", 129, 32000, 'a'),
        make_encoded("MULTI_B", 130, 32769, '7'),
        make_encoded("MULTI_C", 13, 33000, 'a'),
    );
    assert!(project(&multi_line).is_quarantined(), "multi chunk must quarantine");
    assert_no_secret(&multi_line, "multi chunk");
    let fw_eq_payload = format!("{clean}?foo=1&注意xsec_token＝SECRET_R17_MIX");
    let fw_eq_chunk = r17_fill_chunk(&deep(&fw_eq_payload, 129), 32000, '中');
    let fw_eq_line = format!("{prefix} {fw_eq_chunk}");
    assert!(project(&fw_eq_line).is_quarantined(), "fw eq chunk must quarantine");
    assert_no_secret(&fw_eq_line, "fw eq chunk");

    // 公共树/API/导出同样不得泄漏，并保留可安全解析的元数据。
    let root = tempfile::tempdir().unwrap();
    let lib = Fullfold::open(root.path()).unwrap();
    let keep_html = format!("{clean}?foo=1。https://example.com/path?xsec_token=KEEP_R17_TREE_QNX");
    let body = format!("{prefix} {lit_chunk} {keep_html}");
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/rework17".to_string(),
            title: "第十七轮边界".to_string(),
            site: "example.com".to_string(),
            excerpt: Some(body.clone()),
            ..Default::default()
        },
        note: body.clone(),
        article: Some(CaptureArticle {
            markdown: body.clone(),
            html: format!("<!doctype html><html><body><pre>{body}</pre></body></html>"),
            text: body.clone(),
            ..Default::default()
        }),
        ..Default::default()
    };
    let rep = lib.save_capture(&payload, &mut |_| {}).unwrap();
    assert_eq!(rep.accepted, 1);
    let item_id = rep.items[0].clone();
    let item_dir = item_dir_of(root.path(), &item_id);
    let content = String::from_utf8_lossy(&std::fs::read(item_dir.join("files/content.md")).unwrap())
        .into_owned();
    let snapshot =
        std::fs::read_to_string(item_dir.join("files/snapshot.html")).unwrap_or_default();
    let item = std::fs::read_to_string(item_dir.join("item.json")).unwrap_or_default();
    let quiet = lib.export_quiet_markdown(&item_id, false).unwrap().markdown;
    let article_export = lib
        .article_markdown_for_export(&item_id, false, "zh-CN")
        .unwrap()
        .unwrap();
    for (label, text) in [
        ("content", content.as_str()),
        ("snapshot", snapshot.as_str()),
        ("item", item.as_str()),
        ("quiet", quiet.as_str()),
        ("article_export", article_export.as_str()),
    ] {
        assert!(!text.contains("SECRET_R17"), "{label} leaked: {text}");
    }
    assert_no_prefix_in_tree(root.path(), "SECRET_R17");
    let query = format!(
        "{:?}",
        lib.query(
            &fullfold_core::Filter::default(),
            fullfold_core::Sort::AddedDesc,
            0,
            20
        )
        .unwrap()
    );
    let search = format!("{:?}", lib.search_groups("SECRET_R17", None, 20).unwrap());
    assert!(!query.contains("SECRET_R17"), "{query}");
    assert!(!search.contains("SECRET_R17"), "{search}");
    let dest = tempfile::tempdir().unwrap();
    let exported = lib
        .export_library(
            dest.path(),
            &fullfold_core::library_export::LibraryExportOptions::default(),
            &std::sync::atomic::AtomicBool::new(false),
            &mut |_| {},
        )
        .unwrap();
    assert_no_prefix_in_tree(&exported.output_dir, "SECRET_R17");
}

fn null_css_escaped(text: &str) -> String {
    text.replace('\0', "")
}
