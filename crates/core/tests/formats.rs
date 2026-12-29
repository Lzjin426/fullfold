//! 图片格式入库矩阵回归：SVG 栅格化派生、TIFF/BMP/ICO 派生 PNG、
//! AVIF/HEIC 明确拒绝，以及采集链路（图库存图 + 文章内联图）的派生与改写。
//!
//! 基线（改动前）：SVG 导入直接失败；BMP/TIFF/ICO 可导入、可出缩略图；
//! AVIF/HEIC 的失败文案含糊（"暂不支持 Avif 格式" / "无法识别图片格式"）。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource, Fullfold,
    ImportSource,
};

fn unique_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "fullfold-formats-{tag}-{}-{nanos}",
        std::process::id()
    ))
}

fn library(tag: &str) -> (Fullfold, PathBuf) {
    let dir = unique_dir(tag);
    let backend = Fullfold::open(&dir).expect("打开测试库");
    (backend, dir)
}

fn import_bytes(backend: &Fullfold, bytes: Vec<u8>, filename: &str) -> fullfold_core::ImportReport {
    backend
        .import(
            vec![ImportSource::Bytes {
                bytes,
                filename: filename.to_string(),
            }],
            &mut |_| {},
        )
        .expect("导入调用")
}

const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80" fill="#3366cc"/></svg>"##;

fn svg_bytes() -> Vec<u8> {
    SVG.as_bytes().to_vec()
}

fn bmp_bytes() -> Vec<u8> {
    let img = image::RgbImage::from_pixel(12, 8, image::Rgb([0, 128, 0]));
    let mut bytes = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Bmp)
        .unwrap();
    bytes
}

fn tiff_bytes() -> Vec<u8> {
    let img = image::RgbImage::from_pixel(14, 9, image::Rgb([20, 40, 160]));
    let mut bytes = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Tiff)
        .unwrap();
    bytes
}

fn ico_bytes() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(16, 16, image::Rgba([200, 100, 50, 255]));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Ico)
        .unwrap();
    bytes
}

fn ftyp_bytes(brand: &[u8; 4]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&32u32.to_be_bytes());
    bytes.extend_from_slice(b"ftyp");
    bytes.extend_from_slice(brand);
    bytes.extend_from_slice(&0u32.to_be_bytes());
    bytes.extend_from_slice(b"mif1");
    bytes.extend_from_slice(&0u32.to_be_bytes());
    bytes.extend_from_slice(&8u32.to_be_bytes());
    bytes.extend_from_slice(b"mdat");
    bytes
}

fn png_bytes(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(width, height, image::Rgba(color));
    let mut bytes = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
        .unwrap();
    bytes
}

fn read_png(path: &Path) -> image::DynamicImage {
    let bytes = fs::read(path).expect("读取派生图");
    image::load_from_memory_with_format(&bytes, image::ImageFormat::Png).expect("解码 PNG")
}

fn assert_derived_item(backend: &Fullfold, report: &fullfold_core::ImportReport, tag: &str) {
    assert_eq!(report.imported, 1, "{tag} 应导入成功：{report:?}");
    let id = &report.imported_ids[0];
    let item = backend.item(id).expect("读取条目");
    assert_eq!(item.ext, tag, "扩展名保持原样");
    assert_eq!(
        item.render.as_deref(),
        Some("files/render.png"),
        "{tag} 必须记录派生 PNG"
    );

    // 原文件保留且字节未改写（数据真相源）。
    let original = backend.original_path(id).expect("原图路径");
    assert_eq!(
        original.extension().and_then(|e| e.to_str()),
        Some(tag),
        "原文件扩展名必须是 {tag}"
    );
    // 展示链路（缩略图 + 灯箱）用派生 PNG。
    let preview = backend.preview_path(id).expect("展示路径");
    assert_eq!(
        preview.file_name().and_then(|n| n.to_str()),
        Some("render.png"),
        "{tag} 灯箱应使用派生 PNG：{}",
        preview.display()
    );
    let thumb = backend.thumbnail(id, 256).expect("生成缩略图");
    let thumb_bytes = fs::read(&thumb).expect("读取缩略图");
    assert_eq!(&thumb_bytes[..2], &[0xFF, 0xD8], "缩略图必须是 JPEG");
    let thumb_image = image::load_from_memory(&thumb_bytes).expect("解码缩略图");
    assert!(thumb_image.width() <= 256 && thumb_image.height() <= 256);
}

#[test]
fn svg_import_keeps_original_and_generates_render_png() {
    let (backend, dir) = library("svg");
    let report = import_bytes(&backend, svg_bytes(), "diagram.svg");
    assert_derived_item(&backend, &report, "svg");
    let id = &report.imported_ids[0];

    // 原文件逐字节保留 SVG。
    let original = backend.original_path(id).expect("原图");
    assert_eq!(fs::read(&original).expect("读原图"), svg_bytes());
    // 派生 PNG 尺寸 = 固有 120×80 等比放大到长边 1024。
    let item = backend.item(id).expect("条目");
    assert_eq!((item.width, item.height), (1024, 683));
    let render = read_png(&backend.preview_path(id).expect("render"));
    assert_eq!((render.width(), render.height()), (1024, 683));
    assert!(!item.palette.is_empty(), "SVG 色板来自派生图");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn svg_imported_from_folder_scan_is_rasterized() {
    // 目录导入会按扩展名收集；.svg 必须进入候选而不是被静默跳过。
    let (backend, dir) = library("svg-dir");
    let src = dir.join("incoming");
    fs::create_dir_all(&src).expect("mkdir");
    fs::write(src.join("icon.svg"), SVG).expect("写 svg");
    fs::write(src.join("photo.bmp"), bmp_bytes()).expect("写 bmp");
    let report = backend
        .import(vec![ImportSource::Paths(vec![src])], &mut |_| {})
        .expect("目录导入");
    assert_eq!(report.imported, 2, "{report:?}");
    for id in &report.imported_ids {
        let item = backend.item(id).expect("条目");
        assert!(item.render.is_some(), "目录导入的 {} 也要有派生图", item.ext);
    }
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn bitmap_formats_import_with_render_png_and_working_thumbnails() {
    for (tag, bytes) in [
        ("bmp", bmp_bytes()),
        ("tiff", tiff_bytes()),
        ("ico", ico_bytes()),
    ] {
        let (backend, dir) = library(tag);
        let report = import_bytes(&backend, bytes.clone(), &format!("sample.{tag}"));
        assert_derived_item(&backend, &report, tag);
        let id = &report.imported_ids[0];
        // 原文件字节不变。
        assert_eq!(fs::read(backend.original_path(id).expect("原图")).expect("读"), bytes);
        let render = read_png(&backend.preview_path(id).expect("render"));
        let item = backend.item(id).expect("条目");
        assert_eq!((render.width(), render.height()), (item.width, item.height));
        let _ = fs::remove_dir_all(dir);
    }
}

#[test]
fn avif_and_heic_import_fail_with_clear_message() {
    for (tag, bytes) in [
        ("avif", ftyp_bytes(b"avif")),
        ("heic", ftyp_bytes(b"heic")),
        // 扩展名命中、字节嗅探不命中（截断文件）也必须给同样提示。
        ("avif", b"truncated".to_vec()),
    ] {
        let (backend, dir) = library(&format!("{tag}-reject"));
        let report = import_bytes(&backend, bytes, &format!("photo.{tag}"));
        assert_eq!(report.imported, 0, "{tag} 不应导入");
        let (_, reason) = report.failed.first().expect("必须有失败项");
        assert_eq!(
            reason, "AVIF/HEIC 暂不支持，请转为 PNG/JPG 导入",
            "{tag} 的提示必须明确可执行"
        );
        let _ = fs::remove_dir_all(dir);
    }
}

#[test]
fn svg_with_generic_filename_is_detected_by_content() {
    // 粘贴/拖入的文件名不可靠时，按文档头识别 SVG。
    let (backend, dir) = library("svg-sniff");
    let report = import_bytes(&backend, svg_bytes(), "pasted-image");
    assert_eq!(report.imported, 1, "{report:?}");
    let item = backend.item(&report.imported_ids[0]).expect("条目");
    assert_eq!(item.ext, "svg");
    assert!(item.render.is_some());
    let _ = fs::remove_dir_all(dir);
}

fn svg_capture_payload() -> (CapturePayload, String) {
    let data_url = format!(
        "data:image/svg+xml;base64,{}",
        base64(&svg_bytes())
    );
    let markdown = format!("# 标题\n\n![示意图]({data_url})\n\n正文。\n");
    (
        CapturePayload {
            video: None,
            refresh: false,
            kind: CaptureKind::Article,
            source: CaptureSource {
                url: "https://example.com/post".into(),
                title: "示例文章".into(),
                site: "example.com".into(),
                ..Default::default()
            },
            images: vec![CaptureImage {
                url: data_url.clone(),
                alt: "示意图".into(),
                role: "inline".into(),
                ..Default::default()
            }],
            article: Some(CaptureArticle {
                markdown,
                html: String::new(),
                text: "标题 示意图 正文。".into(),
                reading_min: 1,
                template: None,
                chat: None,
                ..CaptureArticle::default()
            }),
            ..Default::default()
        },
        data_url,
    )
}

fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

#[test]
fn article_capture_rewrites_svg_inline_refs_to_render_png() {
    let (backend, dir) = library("capture-svg-article");
    let (payload, _data_url) = svg_capture_payload();
    let report = backend
        .save_capture(&payload, &mut |_| {})
        .expect("文章捕获");
    assert_eq!(report.accepted, 1, "{report:?}");
    let id = &report.items[0];
    let item = backend.item(id).expect("条目");
    // 派生 PNG 被登记为内联图（尺寸来自渲染结果），且文件存在。
    assert_eq!(item.inline_images.len(), 1, "{:?}", item.inline_images);
    let inline = &item.inline_images[0];
    assert!(inline.path.ends_with(".png"), "内联引用必须指向 PNG：{inline:?}");
    assert_eq!((inline.width, inline.height), (1024, 683));

    let doc = backend.article(id).expect("正文");
    let markdown = fs::read_to_string(&doc.markdown_path).expect("读正文");
    assert!(
        markdown.contains(&inline.path),
        "markdown 必须改写为本地派生图：{markdown}"
    );
    assert!(!markdown.contains("data:image/svg"), "原始 data URL 不应残留");
    let png_path = doc
        .markdown_path
        .parent()
        .unwrap()
        .join("inline")
        .join(inline.path.rsplit('/').next().unwrap());
    let decoded = read_png(&png_path);
    assert_eq!((decoded.width(), decoded.height()), (1024, 683));
    // 原 SVG 也保留在同目录，数据真相源不丢。
    let svg_path = png_path.with_extension("svg");
    assert_eq!(fs::read(&svg_path).expect("原 SVG"), svg_bytes());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn article_capture_enforces_inline_data_limits() {
    let (backend, dir) = library("capture-limits");
    let mut markdown = String::new();
    let mut images = Vec::new();
    for index in 0..22u8 {
        // 每张颜色不同 → 不同的 sha 与 data URL，避免被当作重复图。
        let png = png_bytes(4, 4, [index, index.wrapping_mul(7), 30, 255]);
        let data_url = format!("data:image/png;base64,{}", base64(&png));
        markdown.push_str(&format!("![i{index}]({data_url})\n\n"));
        images.push(CaptureImage {
            url: data_url,
            role: "inline".into(),
            ..Default::default()
        });
    }
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/many".into(),
            title: "多图文章".into(),
            ..Default::default()
        },
        images,
        article: Some(CaptureArticle {
            markdown,
            html: String::new(),
            text: "多图".into(),
            reading_min: 1,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).expect("捕获");
    assert_eq!(report.accepted, 1);
    // 超过 20 张的部分跳过并记录在捕获报告里。
    let skipped: Vec<_> = report
        .failed
        .iter()
        .filter(|(_, reason)| reason.contains("上限"))
        .collect();
    assert_eq!(skipped.len(), 2, "22 张应跳过 2 张：{:?}", report.failed);
    let item = backend.item(&report.items[0]).expect("条目");
    assert_eq!(item.inline_images.len(), 20, "单页最多落 20 张内联 data 图");
    // 超限项不能被当成外链失败，避免阅读器弹「外链图片未本地化」。
    assert!(item.failed_images.is_empty(), "{:?}", item.failed_images);
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn oversized_inline_data_image_is_skipped() {
    let (backend, dir) = library("capture-oversize");
    // 构造解码后 >2MB 的 PNG：1200×1200 随机噪点 PNG 压缩后仍有数 MB。
    let mut img = image::RgbaImage::new(1200, 1200);
    let mut seed = 0x1234_5678u32;
    for pixel in img.pixels_mut() {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        *pixel = image::Rgba([(seed >> 24) as u8, (seed >> 16) as u8, (seed >> 8) as u8, 255]);
    }
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .unwrap();
    assert!(png.len() > 2 * 1024 * 1024, "测试样本必须超 2MB：{}", png.len());
    assert!(png.len() < 20 * 1024 * 1024, "测试样本不应触发单图 20MB 上限");
    let data_url = format!("data:image/png;base64,{}", base64(&png));
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/big".into(),
            title: "大图".into(),
            ..Default::default()
        },
        images: vec![CaptureImage {
            url: data_url,
            role: "inline".into(),
            ..Default::default()
        }],
        // Markdown 保持小体积：大 data URL 走图片载荷而不是正文，
        // 避免先被 1MB Markdown 上限整单拒绝，测不到单图 2MB 跳过。
        article: Some(CaptureArticle {
            markdown: "![大图](https://example.com/big.png)\n".into(),
            html: String::new(),
            text: "大图".into(),
            reading_min: 1,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).expect("捕获");
    assert_eq!(report.accepted, 1);
    let (_, reason) = report.failed.first().expect("必须有跳过记录");
    assert!(reason.contains("2MB"), "提示要说明原因：{reason}");
    let item = backend.item(&report.items[0]).expect("条目");
    assert!(item.inline_images.is_empty());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn gallery_capture_of_svg_keeps_original_and_uses_render_for_preview() {
    let (backend, dir) = library("capture-svg-gallery");
    let data_url = format!("data:image/svg+xml;base64,{}", base64(&svg_bytes()));
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: "https://example.com/page".into(),
            title: "页面".into(),
            ..Default::default()
        },
        images: vec![CaptureImage {
            url: "https://example.com/logo.svg".into(),
            alt: "标志".into(),
            role: "cover".into(),
            data_base64: Some(data_url),
            ..Default::default()
        }],
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).expect("存图");
    assert_eq!(report.accepted, 1, "{report:?}");
    let id = &report.items[0];
    let item = backend.item(id).expect("条目");
    assert_eq!(item.ext, "svg");
    assert_eq!(item.render.as_deref(), Some("files/render.png"));
    let original = backend.original_path(id).expect("原图");
    assert_eq!(fs::read(&original).expect("读"), svg_bytes(), "采集也要保留原 SVG");
    let preview = backend.preview_path(id).expect("预览");
    assert_eq!(preview.file_name().and_then(|n| n.to_str()), Some("render.png"));
    let thumb = backend.thumbnail(id, 256).expect("缩略图");
    assert!(thumb.is_file());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn markdown_refs_pointing_to_svg_url_are_rewritten_to_derived_png() {
    // 远程 .svg 图片经扩展原样传回字节：markdown 引用应指向派生 PNG。
    let (backend, dir) = library("capture-svg-url");
    let data_url = format!("data:image/svg+xml;base64,{}", base64(&svg_bytes()));
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/diagram".into(),
            title: "图解".into(),
            ..Default::default()
        },
        images: vec![CaptureImage {
            url: "https://cdn.example.com/diagram.svg".into(),
            role: "inline".into(),
            data_base64: Some(data_url),
            ..Default::default()
        }],
        article: Some(CaptureArticle {
            markdown: "![图解](https://cdn.example.com/diagram.svg)\n".into(),
            html: String::new(),
            text: "图解".into(),
            reading_min: 1,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).expect("捕获");
    let id = &report.items[0];
    let doc = backend.article(id).expect("正文");
    let markdown = fs::read_to_string(&doc.markdown_path).expect("读正文");
    assert!(
        !markdown.contains("diagram.svg"),
        "markdown 不应再引用原 SVG 地址：{markdown}"
    );
    assert!(
        markdown.contains("files/inline/") && markdown.contains(".png"),
        "markdown 应指向派生 PNG：{markdown}"
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn quiet_markdown_export_of_svg_uses_derived_png() {
    // Quiet 只认 jpeg/png/gif/webp/bmp：SVG 条目导出必须指向派生 PNG，
    // 而不是把原 SVG 交给 Quiet（会被静默忽略、文档缺图）。
    let (backend, dir) = library("quiet-svg");
    let report = import_bytes(&backend, svg_bytes(), "diagram.svg");
    let id = &report.imported_ids[0];
    let export = backend.export_quiet_markdown(id, false).expect("导出 Quiet Markdown");
    assert_eq!(export.assets.len(), 1, "{:?}", export.assets);
    let asset = &export.assets[0];
    assert_eq!(
        asset.file_name().and_then(|name| name.to_str()),
        Some("render.png"),
        "Quiet 导出应使用派生 PNG：{}",
        asset.display()
    );
    assert!(
        export.markdown.contains("render.png"),
        "markdown 应引用派生 PNG：{}",
        export.markdown
    );
    let _ = fs::remove_dir_all(dir);
}

fn data_url(mime: &str, bytes: &[u8]) -> String {
    format!("data:{mime};base64,{}", base64(bytes))
}

fn modern_original(brand: &[u8; 4], salt: &[u8]) -> Vec<u8> {
    let mut bytes = ftyp_bytes(brand);
    bytes.extend_from_slice(salt);
    bytes
}

fn ftyp_with_compatible(major: &[u8; 4], compatible: &[&[u8; 4]], salt: &[u8]) -> Vec<u8> {
    let size = 16 + compatible.len() * 4;
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&(size as u32).to_be_bytes());
    bytes.extend_from_slice(b"ftyp");
    bytes.extend_from_slice(major);
    bytes.extend_from_slice(&0u32.to_be_bytes());
    for brand in compatible {
        bytes.extend_from_slice(*brand);
    }
    bytes.extend_from_slice(salt);
    bytes
}

#[test]
fn gallery_capture_of_avif_keeps_original_bytes_and_separate_preview() {
    let (backend, dir) = library("capture-avif-gallery");
    let original = modern_original(b"avif", b"original-avif-bytes-not-preview");
    let preview = png_bytes(24, 18, [200, 40, 30, 255]);
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: "https://example.com/page".into(),
            title: "页面".into(),
            ..Default::default()
        },
        images: vec![CaptureImage {
            url: "https://example.com/photo.avif".into(),
            alt: "AVIF 原图".into(),
            role: "cover".into(),
            data_base64: Some(data_url("image/avif", &original)),
            preview_data_base64: Some(data_url("image/webp", &preview)),
            ..Default::default()
        }],
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).expect("存图");
    assert_eq!(report.accepted, 1, "{report:?}");
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    let id = &report.items[0];
    let item = backend.item(id).expect("条目");
    assert_eq!(item.ext, "avif");
    assert_eq!(item.bytes, original.len() as u64);
    assert_eq!(item.render.as_deref(), Some("files/render.png"));
    assert_eq!((item.width, item.height), (24, 18));
    assert_eq!(
        fs::read(backend.original_path(id).expect("原图")).expect("读原图"),
        original,
        "AVIF 原图必须逐字节保留，不能被预览替换"
    );
    let preview_path = backend.preview_path(id).expect("预览");
    assert_eq!(
        preview_path.file_name().and_then(|n| n.to_str()),
        Some("render.png")
    );
    assert_ne!(fs::read(&preview_path).expect("读预览"), original);
    let decoded = read_png(&preview_path);
    assert_eq!((decoded.width(), decoded.height()), (24, 18));
    let thumb = backend.thumbnail(id, 256).expect("缩略图");
    assert!(thumb.is_file());
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn article_capture_of_avif_and_heic_keeps_originals_and_maps_fallback_urls() {
    let (backend, dir) = library("capture-modern-article");
    let avif = modern_original(b"avif", b"cover-avif-original");
    let heic = modern_original(b"heic", b"inline-heic-original");
    let cover_preview = png_bytes(20, 12, [210, 50, 40, 255]);
    let inline_preview = png_bytes(16, 10, [30, 160, 90, 255]);
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: "https://example.com/post".into(),
            title: "现代格式文章".into(),
            site: "example.com".into(),
            ..Default::default()
        },
        images: vec![
            CaptureImage {
                url: "https://example.com/photo.avif".into(),
                alt: "封面".into(),
                role: "cover".into(),
                data_base64: Some(data_url("image/avif", &avif)),
                preview_data_base64: Some(data_url("image/webp", &cover_preview)),
                fallback_urls: vec!["https://example.com/photo-small.jpg".into()],
                ..Default::default()
            },
            CaptureImage {
                url: "https://example.com/body.heic".into(),
                alt: "正文图".into(),
                role: "inline".into(),
                data_base64: Some(data_url("image/heic", &heic)),
                preview_data_base64: Some(data_url("image/webp", &inline_preview)),
                ..Default::default()
            },
        ],
        article: Some(CaptureArticle {
            markdown: "![封面](https://example.com/photo-small.jpg)\n\n![正文](https://example.com/body.heic)\n".into(),
            html: "<!doctype html><html><body><img src=\"https://example.com/photo-small.jpg\"><img src=\"https://example.com/body.heic\"></body></html>".into(),
            text: "封面 正文".into(),
            reading_min: 1,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).expect("文章捕获");
    assert_eq!(report.accepted, 1, "{report:?}");
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    let id = &report.items[0];
    let item = backend.item(id).expect("条目");
    assert_eq!(item.cover.as_deref(), Some("files/cover.png"));
    assert_eq!((item.width, item.height), (20, 12));
    assert_eq!(item.inline_images.len(), 2, "{:?}", item.inline_images);

    let dir_of_item = backend.original_path(id).expect("原图").parent().unwrap().parent().unwrap().to_path_buf();
    assert_eq!(fs::read(dir_of_item.join("files/cover.png")).expect("封面预览"), cover_preview);
    assert_eq!(fs::read(dir_of_item.join("files/cover.avif")).expect("封面原图"), avif);
    let inline_rel = item
        .inline_images
        .iter()
        .map(|image| image.path.clone())
        .find(|path| path.starts_with("files/inline/"))
        .expect("正文内联图");
    assert!(inline_rel.ends_with(".png"), "{inline_rel}");
    assert_eq!((item.inline_images.iter().find(|i| i.path == inline_rel).unwrap().width, item.inline_images.iter().find(|i| i.path == inline_rel).unwrap().height), (16, 10));
    let inline_original = dir_of_item.join(&inline_rel).with_extension("heic");
    assert_eq!(fs::read(&inline_original).expect("正文 HEIC 原图"), heic);
    assert!(dir_of_item.join(&inline_rel).is_file());

    let doc = backend.article(id).expect("正文");
    let markdown = fs::read_to_string(&doc.markdown_path).expect("读正文");
    assert!(markdown.contains("files/cover.png"), "{markdown}");
    assert!(markdown.contains(&inline_rel), "{markdown}");
    assert!(!markdown.contains("photo-small.jpg"), "降级候选 URL 也应映射到本地：{markdown}");
    assert!(!markdown.contains("body.heic"), "{markdown}");
    let snapshot = fs::read_to_string(doc.html_path.expect("快照")).expect("读快照");
    // 快照位于 files/ 下，清洗器会把本地路径写成相对快照的 cover.png / inline/*.png。
    assert!(snapshot.contains("cover.png"), "{snapshot}");
    assert!(snapshot.contains(inline_rel.trim_start_matches("files/")), "{snapshot}");
    assert!(!snapshot.contains("photo-small.jpg"), "{snapshot}");
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn generic_heif_brands_stay_heif_and_specific_brands_still_win() {
    let (backend, dir) = library("capture-generic-heif");
    let preview = png_bytes(18, 12, [70, 120, 200, 255]);
    let cases: Vec<(Vec<u8>, &str, &str)> = vec![
        // 仅通用品牌（mif1/heif）：不借 MIME meta 猜 avif/heic，保守按 heif 保留。
        (
            ftyp_with_compatible(b"mif1", &[b"heif"], b"generic-mif1-heif"),
            "image/heic",
            "heif",
        ),
        (
            ftyp_with_compatible(b"heif", &[b"mif1"], b"generic-heif-mif1"),
            "image/avif",
            "heif",
        ),
        // 有具体编码品牌时仍按具体品牌落盘。
        (
            ftyp_with_compatible(b"mif1", &[b"avif"], b"specific-avif"),
            "application/octet-stream",
            "avif",
        ),
        (
            ftyp_with_compatible(b"mif1", &[b"heic"], b"specific-heic"),
            "application/octet-stream",
            "heic",
        ),
    ];
    let images: Vec<CaptureImage> = cases
        .iter()
        .enumerate()
        .map(|(index, (original, meta, _))| CaptureImage {
            url: format!("https://example.com/modern-{index}.{meta}"),
            alt: format!("现代格式 {index}"),
            role: "cover".into(),
            data_base64: Some(data_url(meta, original)),
            preview_data_base64: Some(data_url("image/webp", &preview)),
            ..Default::default()
        })
        .collect();
    let payload = CapturePayload {
        video: None,
        refresh: false,
        kind: CaptureKind::Images,
        source: CaptureSource {
            url: "https://example.com/page".into(),
            title: "通用容器品牌".into(),
            ..Default::default()
        },
        images,
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).expect("存图");
    assert_eq!(report.accepted, cases.len(), "{report:?}");
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    for (index, ((expected_bytes, _, expected_ext), id)) in
        cases.iter().zip(report.items.iter()).enumerate()
    {
        let item = backend.item(id).expect("条目");
        assert_eq!(
            item.ext, *expected_ext,
            "case {index}: 只按具体编码品牌，不凭通用容器品牌武断判断"
        );
        let original = backend.original_path(id).expect("原图路径");
        assert_eq!(
            original.extension().and_then(|value| value.to_str()),
            Some(*expected_ext)
        );
        assert_eq!(
            &fs::read(&original).expect("读取原图"),
            expected_bytes,
            "case {index}: 现代格式原文件必须原样保留"
        );
    }
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn modern_capture_without_valid_preview_fails_truthfully() {
    let (backend, dir) = library("capture-modern-no-preview");
    let original = modern_original(b"avif", b"avif-without-preview");
    for (preview, expected) in [
        (None, "modern_preview_required"),
        (Some(data_url("image/png", b"not-a-png")), "modern_preview_invalid"),
    ] {
        let payload = CapturePayload {
            video: None,
            refresh: false,
            kind: CaptureKind::Images,
            source: CaptureSource {
                url: "https://example.com/page".into(),
                title: "页面".into(),
                ..Default::default()
            },
            images: vec![CaptureImage {
                url: "https://example.com/no-preview.avif".into(),
                role: "cover".into(),
                data_base64: Some(data_url("image/avif", &original)),
                preview_data_base64: preview,
                ..Default::default()
            }],
            ..Default::default()
        };
        let report = backend.save_capture(&payload, &mut |_| {}).expect("存图");
        assert_eq!(report.accepted, 0, "缺少/无效预览不得假成功：{report:?}");
        let (_, reason) = report.failed.first().expect("必须报告失败");
        assert_eq!(reason, expected);
    }
    let _ = fs::remove_dir_all(dir);
}
