#[::core::prelude::v1::test]
fn collects_only_local_unique_images() {
    let markdown = concat!(
        "![a](files/a.png)\n",
        "![b](https://example.com/b.gif)\n",
        "![c](files/a.png)\n",
        "![d](data:image/png;base64,AAAA)\n",
        "![e](files/diagram.webp \"标题\")\n",
    );
    assert_eq!(
        super::collect_local_image_targets(markdown),
        vec!["files/a.png".to_string(), "files/diagram.webp".to_string()]
    );
}

#[::core::prelude::v1::test]
fn collects_remote_image_targets_without_duplicates() {
    let markdown = concat!(
        "![a](https://images.example.com/a.jpg)\n",
        "![b](http://images.example.com/b.jpg)\n",
        "![c](//images.example.com/c.jpg)\n",
        "![d](https://images.example.com/a.jpg)\n",
        "![e](files/local.png)\n",
        "![f](data:image/png;base64,AAAA)\n",
    );
    assert_eq!(
        super::collect_remote_image_targets(markdown),
        vec![
            "https://images.example.com/a.jpg".to_string(),
            "http://images.example.com/b.jpg".to_string(),
            "//images.example.com/c.jpg".to_string(),
        ]
    );
}

fn write_jpeg(path: &std::path::Path, width: u32, height: u32) {
    let image = image::RgbImage::from_pixel(width, height, image::Rgb([120, 140, 160]));
    image.save(path).expect("write jpeg");
}

#[::core::prelude::v1::test]
fn oversized_static_image_gets_small_display_copy_and_original_is_untouched() {
    let base = temp_case("static-large");
    let dir = base.join("files");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let source = dir.join("cover.jpg");
    write_jpeg(&source, 2400, 1200);
    let original_bytes = std::fs::read(&source).expect("read original");

    let map = super::hydrate("![cover](cover.jpg)", &dir, &base.join("cache"));
    let display = map.get("cover.jpg").expect("display copy mapping");
    assert_ne!(display, &source, "必须使用缓存副本而不是原图");
    let decoded = image::open(display).expect("decode display copy");
    assert!(
        decoded.width().max(decoded.height()) <= 1600,
        "display copy too large: {}x{}",
        decoded.width(),
        decoded.height()
    );
    assert_eq!(decoded.width(), 1600);
    // 原图必须零改动：字节与尺寸都保持原样。
    assert_eq!(std::fs::read(&source).expect("read original after"), original_bytes);
    let original = image::open(&source).expect("decode original");
    assert_eq!((original.width(), original.height()), (2400, 1200));
    let _ = std::fs::remove_dir_all(base);
}

#[::core::prelude::v1::test]
fn small_static_image_is_not_scaled() {
    let base = temp_case("static-small");
    let dir = base.join("files");
    std::fs::create_dir_all(&dir).expect("mkdir");
    write_jpeg(&dir.join("inline.jpg"), 1600, 900);

    let map = super::hydrate("![inline](inline.jpg)", &dir, &base.join("cache"));
    assert!(
        map.is_empty(),
        "≤2048px 的静态图应直接走原图: {map:?}"
    );
    let _ = std::fs::remove_dir_all(base);
}

#[::core::prelude::v1::test]
fn plan_waits_only_when_a_decode_is_pending() {
    let base = temp_case("plan");
    let dir = base.join("files");
    let cache = base.join("cache");
    std::fs::create_dir_all(&dir).expect("mkdir");
    write_jpeg(&dir.join("small.jpg"), 800, 600);
    write_jpeg(&dir.join("huge.jpg"), 2400, 1200);

    let plain = "![s](small.jpg)";
    assert!(!super::needs_preprocess(plain, &dir, &cache));
    assert!(matches!(
        super::plan(plain, &dir, &cache),
        super::HydratePlan::Ready(_)
    ));
    // 先同步规划一次，确认普通文章不会进入等待门。
    let huge = "![h](huge.jpg)";
    assert!(super::needs_preprocess(huge, &dir, &cache));
    assert!(matches!(
        super::plan(huge, &dir, &cache),
        super::HydratePlan::Pending
    ));
    // 后台生成缓存后，再次打开应直接命中缓存、不再等待。
    let _ = super::hydrate(huge, &dir, &cache);
    assert!(!super::needs_preprocess(huge, &dir, &cache));
    assert!(matches!(
        super::plan(huge, &dir, &cache),
        super::HydratePlan::Ready(_)
    ));
    let _ = std::fs::remove_dir_all(base);
}

#[::core::prelude::v1::test]
fn remote_images_get_a_visible_placeholder() {
    let base = temp_case("remote");
    let dir = base.join("files");
    let cache = base.join("cache");
    std::fs::create_dir_all(&dir).expect("mkdir");

    let map = super::hydrate(
        "![a](https://images.example.com/a.jpg)",
        &dir,
        &cache,
    );
    let placeholder = map
        .get("https://images.example.com/a.jpg")
        .expect("remote placeholder mapping");
    assert!(placeholder.is_file());
    let decoded = image::open(placeholder).expect("decode placeholder");
    assert!(decoded.width() > 0 && decoded.height() > 0);
    let _ = std::fs::remove_dir_all(base);
}

#[::core::prelude::v1::test]
fn hydrate_turns_local_gif_into_static_jpeg() {
    let base = std::env::temp_dir().join(format!(
        "fullfold-reader-frames-{}-{}",
        std::process::id(),
        web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let dir = base.join("files");
    let cache = base.join("cache");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let gif_path = dir.join("loop.gif");
    let mut bytes = Vec::new();
    {
        let mut encoder =
            image::codecs::gif::GifEncoder::new_with_speed(&mut bytes, 10);
        let red = image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255]));
        let blue = image::RgbaImage::from_pixel(8, 8, image::Rgba([0, 0, 255, 255]));
        encoder
            .encode_frame(image::Frame::new(red))
            .expect("frame 1");
        encoder
            .encode_frame(image::Frame::new(blue))
            .expect("frame 2");
    }
    std::fs::write(&gif_path, &bytes).expect("gif");

    let map = super::hydrate("![loop](loop.gif)", &dir, &cache);
    let frame = map.get("loop.gif").expect("static frame mapping");
    assert_eq!(frame.extension().and_then(|e| e.to_str()), Some("jpg"));
    assert!(frame.is_file());
    let decoded = image::open(frame).expect("decode static frame");
    assert_eq!(decoded.width(), 8);
    assert_eq!(decoded.height(), 8);
    let _ = std::fs::remove_dir_all(base);
}

fn write_gif(path: &std::path::Path, frames: &[image::RgbaImage]) {
    let mut bytes = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new_with_speed(&mut bytes, 10);
        for frame in frames {
            encoder
                .encode_frame(image::Frame::new(frame.clone()))
                .expect("gif frame");
        }
    }
    std::fs::write(path, bytes).expect("write gif");
}

fn temp_case(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "fullfold-frames-{name}-{}-{}",
        std::process::id(),
        web_time::SystemTime::now()
            .duration_since(web_time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ))
}

#[::core::prelude::v1::test]
fn extra_template_images_join_local_gif_and_remote_placeholder_hydration() {
    let base = temp_case("template-extra");
    let item_dir = base.join("item");
    let dir = item_dir.join("files");
    let cache = base.join("cache");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let gif = dir.join("template-loop.gif");
    write_gif(
        &gif,
        &[
            image::RgbaImage::from_pixel(6, 6, image::Rgba([255, 0, 0, 255])),
            image::RgbaImage::from_pixel(6, 6, image::Rgba([0, 0, 255, 255])),
        ],
    );
    let extra = vec![
        "files/template-loop.gif".to_string(),
        "https://images.example.com/template.jpg".to_string(),
    ];
    assert_eq!(
        super::collect_local_image_targets_with_extra("![body](files/body.jpg)", &extra),
        vec!["files/body.jpg".to_string(), "files/template-loop.gif".to_string()]
    );
    assert_eq!(
        super::collect_remote_image_targets_with_extra("", &extra),
        vec!["https://images.example.com/template.jpg".to_string()]
    );
    let plan = super::plan_with_extra_images("", &extra, &item_dir, &cache);
    assert!(matches!(plan, super::HydratePlan::Pending));
    let map = super::hydrate_with_extra_images("", &extra, &item_dir, &cache);
    let frame = map
        .get("files/template-loop.gif")
        .expect("template gif static frame");
    assert_eq!(frame.extension().and_then(|e| e.to_str()), Some("jpg"));
    assert!(
        map.get("https://images.example.com/template.jpg")
            .is_some_and(|path| path.is_file()),
        "remote template image should use reader_frames placeholder"
    );
    let _ = std::fs::remove_dir_all(base);
}

#[::core::prelude::v1::test]
fn decodes_percent_encoded_local_gif() {
    let base = temp_case("percent");
    assert_eq!(
        super::safe_local_join(std::path::Path::new("C:/demo/files"), "a%20b.gif")
            .unwrap()
            .file_name()
            .unwrap(),
        "a b.gif"
    );
    assert!(super::safe_local_join(std::path::Path::new("C:/demo/files"), "../x.gif").is_none());
    let dir = base.join("files");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let gif = dir.join("loop frame.gif");
    write_gif(
        &gif,
        &[image::RgbaImage::from_pixel(4, 4, image::Rgba([255, 0, 0, 255]))],
    );
    let map = super::hydrate(
        "![loop](loop%20frame.gif)",
        &dir,
        &base.join("cache"),
    );
    assert!(map.contains_key("loop%20frame.gif"));
    assert!(map["loop%20frame.gif"].is_file());
    let _ = std::fs::remove_dir_all(base);
}

#[::core::prelude::v1::test]
fn rejects_absolute_and_parent_traversal_images() {
    let base = temp_case("traversal");
    let dir = base.join("files");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let outside = base.join("secret.gif");
    write_gif(
        &outside,
        &[image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 255, 0, 255]))],
    );
    let markdown = format!(
        "![a](../secret.gif)\n![b]({})\n![c](%2e%2e/secret.gif)",
        outside.to_string_lossy().replace('\\', "/")
    );
    let map = super::hydrate(&markdown, &dir, &base.join("cache"));
    assert!(map.is_empty(), "absolute/parent paths must be rejected: {map:?}");
    let _ = std::fs::remove_dir_all(base);
}

#[::core::prelude::v1::test]
fn transparent_gif_is_composited_on_light_background() {
    let base = temp_case("alpha");
    let dir = base.join("files");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let gif = dir.join("alpha.gif");
    write_gif(
        &gif,
        &[image::RgbaImage::from_pixel(4, 4, image::Rgba([0, 0, 0, 0]))],
    );
    let map = super::hydrate("![a](alpha.gif)", &dir, &base.join("cache"));
    let frame = map.get("alpha.gif").expect("static frame");
    let decoded = image::open(frame).expect("jpeg");
    let pixel = decoded.to_rgb8().get_pixel(0, 0).0;
    assert!(pixel[0] > 200 && pixel[1] > 200 && pixel[2] > 200, "got {pixel:?}");
    let _ = std::fs::remove_dir_all(base);
}

#[::core::prelude::v1::test]
fn cache_path_is_stable_and_source_sensitive() {
    let dir = std::path::Path::new("C:/tmp/frames");
    let src = std::env::temp_dir().join(format!(
        "fullfold-reader-frame-{}.gif",
        std::process::id()
    ));
    std::fs::write(&src, b"GIF89a").expect("write");
    let a = super::frame_cache_path(dir, &src).expect("path");
    let b = super::frame_cache_path(dir, &src).expect("path");
    assert_eq!(a, b);
    assert!(a.to_string_lossy().ends_with(".jpg"));
    let _ = std::fs::remove_file(src);
}

#[::core::prelude::v1::test]
fn same_file_name_in_different_items_gets_distinct_cache_paths() {
    // 不同条目目录下的同名图片（尺寸/内容都相同）必须落在不同缓存键上，
    // 否则切换文章会读到上一篇的首帧缓存。
    let base = temp_case("cache-collision");
    let cache = base.join("cache");
    let a_dir = base.join("items").join("cap_a").join("files");
    let b_dir = base.join("items").join("cap_b").join("files");
    std::fs::create_dir_all(&a_dir).expect("mkdir a");
    std::fs::create_dir_all(&b_dir).expect("mkdir b");
    let a = a_dir.join("cover.gif");
    let b = b_dir.join("cover.gif");
    std::fs::write(&a, b"GIF89a").expect("write a");
    std::fs::write(&b, b"GIF89a").expect("write b");
    let pa = super::frame_cache_path(&cache, &a).expect("path a");
    let pb = super::frame_cache_path(&cache, &b).expect("path b");
    assert_ne!(pa, pb, "同名文件属于不同条目时缓存键不能撞车");
    let _ = std::fs::remove_dir_all(base);
}

#[::core::prelude::v1::test]
#[cfg(not(target_family = "wasm"))]
fn social_deck_thumbnails_are_bounded_128px_and_cached_without_touching_originals() {
    let base = temp_case("social-thumb");
    let dir = base.join("files");
    let cache = base.join("cache");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let big = dir.join("huge-photo.jpg");
    write_jpeg(&big, 1200, 800);
    let original_bytes = std::fs::read(&big).expect("read original");
    let dest = "huge-photo.jpg".to_string();

    // 规划阶段只查缓存，不在 UI 线程解码原图。
    assert!(matches!(
        super::plan_social_thumbs(std::slice::from_ref(&dest), &dir, &cache),
        super::SocialThumbPlan::Pending
    ));
    let thumbs = super::hydrate_social_thumbs(std::slice::from_ref(&dest), &dir, &cache);
    let thumb = thumbs.get(&dest).expect("social thumb mapping");
    assert_ne!(thumb, &big, "迷你缩略图必须是缓存副本，不得直接给原图");
    assert!(
        thumb.to_string_lossy().contains("-thumb128.jpg"),
        "缩略图缓存名应带 128 尺寸后缀: {thumb:?}"
    );
    let decoded = image::open(thumb).expect("decode social thumb");
    assert!(
        decoded.width().max(decoded.height()) <= super::SOCIAL_THUMB_MAX_EDGE,
        "social 缩略图最长边超过 128px: {}x{}",
        decoded.width(),
        decoded.height()
    );
    assert!(decoded.width() > 0 && decoded.height() > 0);
    assert_eq!(std::fs::read(&big).expect("read original after"), original_bytes);

    // 缓存命中后规划直接 Ready，不再需要后台解码。
    match super::plan_social_thumbs(&[dest.clone()], &dir, &cache) {
        super::SocialThumbPlan::Ready(map) => assert_eq!(map.get(&dest), Some(thumb)),
        super::SocialThumbPlan::Pending => panic!("已生成缩略图仍被判 Pending"),
    }

    // 动图也必须安全取静态首帧缩略图。
    let gif = dir.join("anim.gif");
    let frames = vec![
        image::RgbaImage::from_pixel(600, 450, image::Rgba([200, 40, 40, 255])),
        image::RgbaImage::from_pixel(600, 450, image::Rgba([40, 40, 200, 255])),
    ];
    write_gif(&gif, &frames);
    let anim_thumb = super::ensure_social_thumb(&gif, &cache).expect("gif social thumb");
    let decoded = image::open(&anim_thumb).expect("decode gif thumb");
    assert!(decoded.width().max(decoded.height()) <= super::SOCIAL_THUMB_MAX_EDGE);

    // 路径穿越目标被忽略，不读不受信路径。
    let evil = super::hydrate_social_thumbs(&["../outside.jpg".to_string()], &dir, &cache);
    assert!(evil.is_empty());
    let _ = std::fs::remove_dir_all(base);
}
