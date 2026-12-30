//! 文章卡片封面回归：从原件居中裁 2.5:1 横幅再按卡片显示宽度缩放。
//!
//! 覆盖 1240×3920 长图（旧实现 162 宽 → 新封面 1024×410）、透明封面保 PNG、
//! 横图不裁/小图不放大、旧 `-card512` 缓存不命中、原件 SHA256 与 mtime 不变、
//! 文章卡与非文章卡/1024 预览分流。

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use fullfold_core::thumb_names::{self, CacheFormat};
use fullfold_core::{
    Backend, CaptureArticle, CaptureImage, CaptureKind, CapturePayload, CaptureSource, Fullfold,
    ImportSource, meta_dir,
};
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder, Rgba, RgbaImage};
use sha2::{Digest, Sha256};

fn unique_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "fullfold-card-cover-{tag}-{}-{nanos}",
        std::process::id()
    ))
}

fn png_from(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let img = RgbaImage::from_fn(width, height, |x, y| Rgba(pixel(x, y)));
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(img.as_raw(), width, height, ExtendedColorType::Rgba8)
        .expect("编码 PNG");
    bytes
}

fn b64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).map(|b| u32::from(*b)).unwrap_or(0);
        let b2 = chunk.get(2).map(|b| u32::from(*b)).unwrap_or(0);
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

fn capture_article(backend: &Fullfold, slug: &str, cover_png: Vec<u8>) -> String {
    let url = format!("https://example.com/{slug}/cover.png");
    let data = format!("data:image/png;base64,{}", b64(&cover_png));
    let payload = CapturePayload {
        kind: CaptureKind::Article,
        source: CaptureSource {
            url: format!("https://example.com/{slug}"),
            title: format!("测试文章 {slug}"),
            site: "example.com".to_string(),
            author: None,
            published_at: None,
            excerpt: None,
            private_url: None,
        },
        images: vec![CaptureImage {
            url: url.clone(),
            alt: "封面".to_string(),
            caption: String::new(),
            width: 0,
            height: 0,
            role: "cover".to_string(),
            data_base64: Some(data),
            ..Default::default()
        }],
        article: Some(CaptureArticle {
            markdown: format!("# 测试\n\n![封面]({url})\n"),
            html: format!("<html><body><h1>测试</h1><img src=\"{url}\"></body></html>"),
            text: "测试".to_string(),
            reading_min: 1,
            template: None,
            chat: None,
            ..CaptureArticle::default()
        }),
        ..Default::default()
    };
    let report = backend.save_capture(&payload, &mut |_| {}).expect("保存文章");
    assert_eq!(report.accepted, 1, "{report:?}");
    report.items[0].clone()
}

fn decode_dims(path: &std::path::Path) -> (u32, u32) {
    let bytes = fs::read(path).expect("读取封面缓存");
    let image = image::load_from_memory(&bytes).expect("解码封面缓存");
    (image.width(), image.height())
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn set_modified(path: &std::path::Path, time: SystemTime) {
    let file = fs::File::options().write(true).open(path).expect("打开缓存文件");
    file.set_times(fs::FileTimes::new().set_modified(time))
        .expect("设置缓存 mtime");
}

fn cached_file_unchanged(path: &std::path::Path, bytes: &[u8], modified: SystemTime, label: &str) {
    assert_eq!(fs::read(path).expect("读取缓存文件"), bytes, "{label}：缓存命中不得重编码");
    assert_eq!(
        fs::metadata(path).unwrap().modified().unwrap(),
        modified,
        "{label}：缓存命中不得重写缓存文件"
    );
}

fn item_dir_of(library_root: &std::path::Path, source: &std::path::Path) -> PathBuf {
    let mut dir = source.parent().expect("源文件父目录");
    while dir != library_root {
        if dir.join("item.json").is_file() {
            return dir.to_path_buf();
        }
        dir = dir.parent().expect("向上找到条目目录");
    }
    panic!("未找到 item.json");
}

/// 1240×3920 合成长图：顶部/底部蓝，中间 2.5:1 横幅区域为白底 + 模拟文字块与横线。
fn tall_center_band_png() -> Vec<u8> {
    png_from(1240, 3920, |x, y| {
        if (1712..2208).contains(&y) {
            let row = y - 1712;
            let on_line = row % 26 == 0 && row + 2 < 496;
            let in_text = x >= 56
                && x < 1184
                && (6..=20).contains(&(row % 26))
                && ((x - 56) / 14) % 3 != 2;
            if on_line {
                [150, 155, 165, 255]
            } else if in_text {
                [30, 32, 38, 255]
            } else {
                [255, 255, 255, 255]
            }
        } else {
            [30, 60, 200, 255]
        }
    })
}

#[test]
fn tall_article_cover_is_rebuilt_from_original_and_not_from_legacy_card512() {
    let dir = unique_dir("tall");
    let root = dir.join("library");
    let backend = Fullfold::open(&root).expect("打开测试库");
    let id = capture_article(&backend, "tall", tall_center_band_png());

    // 旧实现先做 512 长边缩略图（1240×3920 → 162×512），再居中裁出 162×65。
    let legacy_thumb = backend.thumbnail(&id, 512).expect("普通 512 缩略图");
    let (legacy_w, legacy_h) = decode_dims(&legacy_thumb);
    assert_eq!((legacy_w, legacy_h), (162, 512), "旧缩略图长边 512 对照");
    let legacy_band_h = ((legacy_w as f32 / 2.5).round() as u32).clamp(1, legacy_h);
    assert_eq!(legacy_band_h, 65, "旧实现裁出的卡片横幅仅 162×65");

    // 预置旧 `-card512` 缓存（模拟存量旧库）：新实现不得命中，也不得覆盖删除它。
    let parsed = thumb_names::decode(
        legacy_thumb
            .file_name()
            .and_then(|name| name.to_str())
            .expect("缩略图文件名"),
    )
    .expect("解析普通缩略图名");
    assert_eq!(parsed.px, 512);
    let thumbs_dir = meta_dir(&root).join("cache/thumbs");
    let legacy_card = thumbs_dir.join(format!(
        "v2-{}-{}-512-card512.jpg",
        parsed.key, parsed.mtime
    ));
    fs::write(&legacy_card, b"legacy-blurry-card").expect("写入旧卡片缓存");
    assert!(legacy_card.is_file());

    let cover = backend.card_cover(&id, 512).expect("生成文章卡片封面");
    assert_ne!(cover, legacy_card, "旧 -card512 缓存不得被命中");
    let cover_name = cover.file_name().and_then(|name| name.to_str()).unwrap();
    let expected = thumb_names::encode_card_cover(
        &parsed.key,
        parsed.mtime,
        thumb_names::CARD_COVER_WIDTH,
        CacheFormat::Jpeg,
    );
    assert_eq!(cover_name, expected, "新缓存使用独立 card2-1024 键");
    assert!(cover.is_file());
    let (cover_w, cover_h) = decode_dims(&cover);
    assert_eq!(
        (cover_w, cover_h),
        (1024, 410),
        "1240×3920 长图应产出 1024×410 横幅（旧实现 162×65）"
    );
    assert!(
        cover_w >= thumb_names::card_cover_min_width(2.0),
        "2x 屏 622px 需求必须满足，实际 {cover_w}"
    );
    assert!(cover_w > legacy_w);
    assert_eq!(
        fs::read(&legacy_card).expect("旧缓存仍可读"),
        b"legacy-blurry-card",
        "不得删改旧缓存文件"
    );

    // 居中裁带正确：输出顶行来自白色中间带而不是蓝色；文字块/线条细节缩放后仍在。
    let decoded = image::load_from_memory(&fs::read(&cover).unwrap()).unwrap().to_rgb8();
    let top = decoded.get_pixel(512, 1).0;
    assert!(
        top[0] > 230 && top[1] > 230 && top[2] > 230,
        "顶部应来自白色中间带（无顶部蓝边）：{top:?}"
    );
    let dark = decoded
        .pixels()
        .filter(|p| p.0[0] < 80 && p.0[1] < 80 && p.0[2] < 80)
        .count();
    assert!(dark > 20_000, "文字块/线条细节应保留，实际暗像素 {dark}");

    // 再次请求直接复用新缓存（路径稳定、字节与 mtime 均不变，证明未重编码/重写）。
    let past = UNIX_EPOCH + Duration::from_secs(1_600_000_000);
    set_modified(&cover, past);
    let cached_bytes = fs::read(&cover).expect("读取新封面字节");
    assert_eq!(backend.card_cover(&id, 512).expect("复用缓存"), cover);
    cached_file_unchanged(&cover, &cached_bytes, past, "不透明卡片封面二次命中");

    let cover_bytes = cached_bytes.len();
    let legacy_thumb_bytes = fs::read(&legacy_thumb).expect("读取旧缩略图字节").len();
    let metrics = format!(
        "sample=1240x3920 synthetic\nlegacy_thumb={legacy_w}x{legacy_h} bytes={legacy_thumb_bytes}\nlegacy_card=162x65 (old implementation)\nnew_cover={cover_w}x{cover_h} bytes={cover_bytes}\nnew_cover_file={cover_name}\nneeded_1x={} needed_2x={}\n",
        thumb_names::card_cover_min_width(1.0),
        thumb_names::card_cover_min_width(2.0),
    );
    println!("{metrics}");
    if let Ok(evidence) = std::env::var("FULLFOLD_EVIDENCE_DIR") {
        let evidence = PathBuf::from(evidence);
        let _ = fs::create_dir_all(&evidence);
        let _ = fs::copy(&cover, evidence.join("new_cover_1024x410.jpg"));
        let _ = fs::copy(&legacy_thumb, evidence.join("legacy_thumb_162x512.jpg"));
        if let Ok(original) = backend.preview_path(&id) {
            let _ = fs::copy(original, evidence.join("sample_1240x3920.png"));
        }
        let _ = fs::write(evidence.join("cover_metrics.txt"), metrics);
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn transparent_article_cover_keeps_png_alpha() {
    let dir = unique_dir("transparent");
    let root = dir.join("library");
    let backend = Fullfold::open(&root).expect("打开测试库");
    // 透明底（带隐藏绿色）+ 中间不透明红块：输出必须 PNG 且保持透明、不被黑底/绿边污染。
    let cover_png = png_from(1240, 3920, |x, y| {
        let in_block = (420..820).contains(&x) && (1900..2050).contains(&y);
        if in_block {
            [220, 30, 30, 255]
        } else {
            [0, 255, 0, 0]
        }
    });
    let id = capture_article(&backend, "transparent", cover_png);
    let cover = backend.card_cover(&id, 512).expect("生成透明文章封面");
    assert_eq!(
        cover.file_name().and_then(|name| name.to_str()).map(|n| n.ends_with(".png")),
        Some(true),
        "透明封面必须输出 PNG：{}",
        cover.display()
    );
    let bytes = fs::read(&cover).unwrap();
    assert_eq!(&bytes[..4], b"\x89PNG", "PNG magic");
    let decoded = image::load_from_memory(&bytes).unwrap().to_rgba8();
    assert_eq!(decoded.dimensions(), (1024, 410));
    let corner = decoded.get_pixel(4, 4).0;
    assert_eq!(corner[3], 0, "透明区必须保持 alpha=0（不是黑底）：{corner:?}");
    let center = decoded.get_pixel(512, 205).0;
    assert_eq!(center[3], 255);
    assert!(center[0] > 180 && center[1] < 80 && center[2] < 80, "红块保持原色：{center:?}");

    // 二次调用直接复用 PNG 缓存：路径/字节/mtime 均不变。
    let past = UNIX_EPOCH + Duration::from_secs(1_600_000_000);
    set_modified(&cover, past);
    let cached_bytes = fs::read(&cover).expect("读取透明封面字节");
    assert_eq!(backend.card_cover(&id, 512).expect("复用透明封面"), cover);
    cached_file_unchanged(&cover, &cached_bytes, past, "透明卡片封面二次命中");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn corrupt_item_json_falls_back_to_thumbnail_path_result() {
    let dir = unique_dir("corrupt-item");
    let root = dir.join("library");
    let backend = Fullfold::open(&root).expect("打开测试库");
    let id = capture_article(&backend, "corrupt", tall_center_band_png());
    let source = backend.preview_path(&id).expect("封面源");
    let item_dir = item_dir_of(&root, &source);
    fs::write(item_dir.join("item.json"), b"{not-json").expect("破坏 item.json");

    // 坏 item.json 时应回退调用 thumbnail（二者错误一致），不得把解析错误直接冒到卡片层。
    let cover = backend.card_cover(&id, 512);
    let thumb = backend.thumbnail(&id, 512);
    assert!(cover.is_err(), "损坏 item.json 且无回退图源时返回错误");
    assert_eq!(
        cover.err().map(|e| e.to_string()),
        thumb.err().map(|e| e.to_string()),
        "card_cover 必须回退到 thumbnail 路径，而不是直接返回 read_item_json 错误"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn horizontal_cover_is_not_cropped_and_small_cover_is_not_upscaled() {
    let dir = unique_dir("shapes");
    let root = dir.join("library");
    let backend = Fullfold::open(&root).expect("打开测试库");

    // 横图 1920×700（宽高比 2.74 > 2.5）：不裁上下，按宽度缩到 1024×373。
    let horizontal = png_from(1920, 700, |_, y| {
        if y < 40 { [20, 200, 40, 255] } else { [90, 90, 90, 255] }
    });
    let h_id = capture_article(&backend, "horizontal", horizontal);
    let h_cover = backend.card_cover(&h_id, 512).expect("横图封面");
    let (hw, hh) = decode_dims(&h_cover);
    assert_eq!((hw, hh), (1024, 373), "横图仅等比缩小，不裁成 2.5:1");
    let h_img = image::load_from_memory(&fs::read(&h_cover).unwrap()).unwrap().to_rgb8();
    let top = h_img.get_pixel(512, 1).0;
    assert!(top[1] > 150, "横图顶部绿条保留（未裁切）：{top:?}");

    // 小图 300×120：不超过目标宽，原样输出，不放大。
    let small = png_from(300, 120, |x, _| [x as u8, 80, 120, 255]);
    let s_id = capture_article(&backend, "small", small);
    let s_cover = backend.card_cover(&s_id, 512).expect("小图封面");
    assert_eq!(decode_dims(&s_cover), (300, 120), "小图绝不被放大");
    let s_name = s_cover.file_name().unwrap().to_str().unwrap();
    assert!(s_name.contains("-card2-1024."), "小图仍走新卡片封面键：{s_name}");

    // 小竖图 200×500：只裁居中 200×80，不放大。
    let small_tall = png_from(200, 500, |_, _| [60, 120, 220, 255]);
    let st_id = capture_article(&backend, "small-tall", small_tall);
    let st_cover = backend.card_cover(&st_id, 512).expect("小竖图封面");
    assert_eq!(decode_dims(&st_cover), (200, 80), "小竖图只裁带、不放大");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn non_article_and_1024_preview_keep_normal_thumbnail_path() {
    let dir = unique_dir("split");
    let root = dir.join("library");
    let backend = Fullfold::open(&root).expect("打开测试库");

    // 普通图卡（Image）：card_cover 与 thumbnail 完全一致，不裁不生成 card2 文件。
    let bytes = tall_center_band_png();
    let report = backend
        .import(
            vec![ImportSource::Bytes {
                bytes,
                filename: "long.png".to_string(),
            }],
            &mut |_| {},
        )
        .expect("导入长图");
    let image_id = report.imported_ids[0].clone();
    let normal_512 = backend.thumbnail(&image_id, 512).expect("普通 512 缩略图");
    assert_eq!(
        backend.card_cover(&image_id, 512).expect("普通图卡封面"),
        normal_512,
        "非文章卡不得走文章封面裁剪"
    );
    assert_eq!(decode_dims(&normal_512), (162, 512));

    // 文章卡 1024 预览（信息面板）保持原比例缩略图，不裁横带。
    let article_id = capture_article(&backend, "split", tall_center_band_png());
    let preview_1024 = backend.thumbnail(&article_id, 1024).expect("1024 原比例预览");
    let card_1024 = backend.card_cover(&article_id, 1024).expect("1024 请求不走封面");
    assert_eq!(card_1024, preview_1024);
    let name = preview_1024.file_name().unwrap().to_str().unwrap();
    assert!(name.ends_with("-1024.jpg"), "1024 仍是普通缩略图键：{name}");
    assert!(!name.contains("card2"));
    assert_eq!(decode_dims(&preview_1024), (324, 1024), "原比例 1024 长边");

    // 256 等其他尺寸同理。
    let preview_256 = backend.thumbnail(&article_id, 256).expect("256 缩略图");
    assert_eq!(backend.card_cover(&article_id, 256).expect("256 请求"), preview_256);
    assert_eq!(decode_dims(&preview_256), (81, 256));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn card_cover_keeps_original_bytes_sha256_and_mtime() {
    let dir = unique_dir("immutable");
    let root = dir.join("library");
    let backend = Fullfold::open(&root).expect("打开测试库");
    let id = capture_article(&backend, "immutable", tall_center_band_png());
    let original = backend.preview_path(&id).expect("预览原件路径");
    let before_bytes = fs::read(&original).expect("读取原件");
    let before_sha = sha256_hex(&before_bytes);
    let before_mtime = fs::metadata(&original).unwrap().modified().unwrap();

    let cover = backend.card_cover(&id, 512).expect("生成封面");
    assert!(cover.is_file());

    let after_bytes = fs::read(&original).expect("再次读取原件");
    let after_sha = sha256_hex(&after_bytes);
    let after_mtime = fs::metadata(&original).unwrap().modified().unwrap();
    assert_eq!(after_sha, before_sha, "生成封面不得改动原件内容");
    assert_eq!(after_mtime, before_mtime, "生成封面不得改动原件 mtime");
    let _ = fs::remove_dir_all(&dir);
}
