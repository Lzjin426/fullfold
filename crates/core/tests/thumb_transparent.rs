//! 透明图缩略图回归：真保 alpha、预乘防缩放黑边、不透明图继续走 JPEG、旧缓存键自动失效。

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use fullfold_core::{Backend, Fullfold, ImportSource};
use image::codecs::png::PngEncoder;
use image::codecs::webp::WebPEncoder;
use image::{ExtendedColorType, ImageEncoder, Rgba, RgbaImage};
use sha2::{Digest, Sha256};

fn unique_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "fullfold-thumb-transparent-{tag}-{}-{nanos}",
        std::process::id()
    ))
}

fn png_bytes(img: &RgbaImage) -> Vec<u8> {
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            ExtendedColorType::Rgba8,
        )
        .expect("编码 PNG");
    bytes
}

fn webp_bytes(img: &RgbaImage) -> Vec<u8> {
    let mut bytes = Vec::new();
    WebPEncoder::new_lossless(&mut bytes)
        .write_image(
            img.as_raw(),
            img.width(),
            img.height(),
            ExtendedColorType::Rgba8,
        )
        .expect("编码 WebP");
    bytes
}

/// 600×600 透明底：透明像素故意带“隐藏绿色”RGB，中心 200×200 不透明纯红方块，
/// 右侧接一段半透明红带。正确预乘缩放后透明区变纯透明、红块边缘不应被隐藏绿色污染。
fn transparent_red_png() -> Vec<u8> {
    let mut img = RgbaImage::from_pixel(600, 600, Rgba([0, 255, 0, 0]));
    for y in 200..400 {
        for x in 200..400 {
            img.put_pixel(x, y, Rgba([255, 0, 0, 255]));
        }
        for x in 400..440 {
            img.put_pixel(x, y, Rgba([255, 0, 0, 128]));
        }
    }
    png_bytes(&img)
}

fn opaque_pattern_png() -> Vec<u8> {
    let mut img = RgbaImage::from_pixel(600, 600, Rgba([30, 120, 210, 255]));
    for y in 100..500 {
        for x in 100..500 {
            img.put_pixel(x, y, Rgba([240, 190, 40, 255]));
        }
    }
    png_bytes(&img)
}

fn import_one(backend: &Fullfold, bytes: Vec<u8>, filename: &str) -> String {
    let report = backend
        .import(
            vec![ImportSource::Bytes {
                bytes,
                filename: filename.to_string(),
            }],
            &mut |_| {},
        )
        .expect("导入图片");
    assert_eq!(report.imported, 1, "{report:?}");
    report.imported_ids[0].clone()
}

fn mtime_ms(path: &std::path::Path) -> i64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[test]
fn transparent_png_thumbnail_keeps_alpha_and_avoids_black_or_hidden_rgb_halo() {
    let dir = unique_dir("png");
    let backend = Fullfold::open(&dir).expect("打开测试库");
    let id = import_one(&backend, transparent_red_png(), "transparent.png");

    let thumb = backend.thumbnail(&id, 512).expect("生成缩略图");
    assert_eq!(
        thumb.extension().and_then(|e| e.to_str()),
        Some("png"),
        "透明图缩略图必须是带 alpha 的 PNG：{}",
        thumb.display()
    );
    assert!(
        thumb.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("v2-")),
        "缩略图缓存键必须升级版本段：{}",
        thumb.display()
    );
    let bytes = fs::read(&thumb).expect("读取缩略图");
    assert_eq!(&bytes[..4], b"\x89PNG", "PNG magic");
    let decoded = image::load_from_memory(&bytes).expect("解码缩略图").to_rgba8();
    assert!(decoded.width() <= 512 && decoded.height() <= 512);
    assert_eq!(decoded.width(), 512);
    assert_eq!(decoded.height(), 512);

    // 缩略图四角与边缘必须保持全透明，不能变成纯黑不透明。
    for (x, y) in [(0, 0), (511, 0), (0, 511), (511, 511), (40, 40), (470, 470)] {
        assert_eq!(
            decoded.get_pixel(x, y).0[3],
            0,
            "透明区域 ({x},{y}) 必须保持 alpha=0"
        );
    }
    // 中心保持不透明纯红。
    let center = decoded.get_pixel(256, 256).0;
    assert_eq!(center[3], 255, "中心红块必须不透明：{center:?}");
    assert!(center[0] >= 245 && center[1] <= 10 && center[2] <= 10, "中心应保持纯红：{center:?}");

    // 红块与透明区交界：存在半透明边缘像素，且颜色应仍为红（不能带透明像素的隐藏绿色/黑边）。
    let mut translucent = 0usize;
    for y in 0..decoded.height() {
        for x in 0..decoded.width() {
            let p = decoded.get_pixel(x, y).0;
            if p[3] > 0 && p[3] < 255 {
                translucent += 1;
                assert!(
                    p[0] >= 235 && p[1] <= 20 && p[2] <= 20,
                    "半透明边缘 ({x},{y}) 颜色被污染：{p:?}"
                );
            }
        }
    }
    assert!(translucent > 0, "缩放后的透明边缘应保留半透明过渡像素");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn opaque_png_thumbnail_stays_versioned_jpeg() {
    let dir = unique_dir("opaque");
    let backend = Fullfold::open(&dir).expect("打开测试库");
    let id = import_one(&backend, opaque_pattern_png(), "opaque.png");

    let thumb = backend.thumbnail(&id, 512).expect("生成缩略图");
    let name = thumb
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    assert!(
        name.starts_with("v2-") && name.ends_with(".jpg"),
        "不透明图必须继续输出新版 JPEG 缩略图：{name}"
    );
    let bytes = fs::read(&thumb).expect("读取缩略图");
    assert_eq!(&bytes[..2], &[0xFF, 0xD8], "JPEG magic");
    let decoded = image::load_from_memory(&bytes).expect("解码缩略图");
    assert!(decoded.width() <= 512 && decoded.height() <= 512);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn transparent_webp_thumbnail_keeps_alpha() {
    let dir = unique_dir("webp");
    let backend = Fullfold::open(&dir).expect("打开测试库");
    let mut img = RgbaImage::from_pixel(96, 64, Rgba([0, 0, 0, 0]));
    for y in 16..48 {
        for x in 24..72 {
            img.put_pixel(x, y, Rgba([20, 140, 255, 255]));
        }
    }
    let id = import_one(&backend, webp_bytes(&img), "alpha.webp");

    let thumb = backend.thumbnail(&id, 512).expect("生成缩略图");
    assert_eq!(
        thumb.extension().and_then(|e| e.to_str()),
        Some("png"),
        "透明 WebP 缩略图应为 PNG：{}",
        thumb.display()
    );
    let decoded = image::load_from_memory(&fs::read(&thumb).expect("读取缩略图"))
        .expect("解码缩略图")
        .to_rgba8();
    assert_eq!(decoded.dimensions(), (96, 64));
    assert_eq!(decoded.get_pixel(0, 0).0[3], 0, "透明区域必须保留 alpha=0");
    let center = decoded.get_pixel(48, 32).0;
    assert_eq!(center, [20, 140, 255, 255], "不透明区域颜色保持不变");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn transparent_svg_import_and_quiet_svg_thumbnail_keep_alpha() {
    let dir = unique_dir("svg");
    let backend = Fullfold::open(&dir).expect("打开测试库");
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="96" height="64"><rect x="24" y="16" width="48" height="32" fill="#e53935"/></svg>"##;
    let id = import_one(&backend, svg.as_bytes().to_vec(), "logo.svg");
    let thumb = backend.thumbnail(&id, 512).expect("生成 SVG 缩略图");
    assert_eq!(
        thumb.extension().and_then(|e| e.to_str()),
        Some("png"),
        "透明 SVG 缩略图应为 PNG：{}",
        thumb.display()
    );
    let decoded = image::load_from_memory(&fs::read(&thumb).expect("读取缩略图"))
        .expect("解码缩略图")
        .to_rgba8();
    assert_eq!(decoded.get_pixel(0, 0).0[3], 0, "SVG 透明背景必须保留 alpha=0");
    let svg_center = decoded.get_pixel(decoded.width() / 2, decoded.height() / 2).0;
    assert_eq!(svg_center[3], 255, "SVG 图形中心区域不透明：{svg_center:?}");
    assert!(svg_center[0] > 180 && svg_center[1] < 90, "SVG 图形应保持红色：{svg_center:?}");

    let quiet_svg = dir.join("quiet-logo.svg");
    fs::write(&quiet_svg, svg).expect("写 Quiet SVG");
    let quiet_thumb = backend.quiet_thumbnail(&quiet_svg, 256).expect("生成 Quiet SVG 缩略图");
    assert_eq!(
        quiet_thumb.extension().and_then(|e| e.to_str()),
        Some("png"),
        "Quiet SVG 缩略图应为 PNG：{}",
        quiet_thumb.display()
    );
    let quiet_decoded = image::load_from_memory(&fs::read(&quiet_thumb).expect("读取 Quiet 缩略图"))
        .expect("解码 Quiet 缩略图")
        .to_rgba8();
    assert_eq!(quiet_decoded.get_pixel(0, 0).0[3], 0);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn legacy_black_jpeg_cache_is_not_reused_for_transparent_source() {
    let dir = unique_dir("legacy");
    let backend = Fullfold::open(&dir).expect("打开测试库");
    let bytes = transparent_red_png();
    let id = import_one(&backend, bytes.clone(), "transparent.png");
    let display = backend.preview_path(&id).expect("展示源路径");
    let key = format!("{:x}", Sha256::digest(&bytes));
    let legacy = dir
        .join(".fullfold")
        .join("cache")
        .join("thumbs")
        .join(format!("{key}-{}-512.jpg", mtime_ms(&display)));
    fs::write(&legacy, b"old-black-jpeg").expect("预置旧版黑底缓存");

    let thumb = backend.thumbnail(&id, 512).expect("生成缩略图");
    assert_ne!(thumb, legacy, "旧版黑底 JPEG 缓存不得再被命中");
    assert_eq!(thumb.extension().and_then(|e| e.to_str()), Some("png"));
    assert!(legacy.is_file(), "旧缓存文件允许留在磁盘，由缓存清理回收");
    let _ = fs::remove_dir_all(&dir);
}
