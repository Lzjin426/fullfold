//! 事项 296：剪藏与收图来源、字段与重复保存修复回归（隔离临时库，不访问真实站点）。

use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource, Fullfold,
    ItemKind,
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
