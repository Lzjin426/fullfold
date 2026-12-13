//! 阅读区图片预处理缓存。
//!
//! GPUI 的图片解码会把 GIF/WebP/APNG 的全部帧一次性读入内存；正文里只要有一张
//! 长动图就可能占用数百 MB。这里在文章载入时把本地动图解码为**首帧 JPEG**，
//! 写入库内 `.fullfold/cache/reader-frames/`（旧库 `.tuxia` 同样由 core 的
//! `meta_dir` 兼容），TextView 的 `image_source` 命中后改用静态图。
//!
//! 同一机制也服务静态大图：Unsplash 等 8K 原图解码后可达约 180MB，远超阅读器的
//! 图片缓存预算。最大边超过 2048px 的本地静态图会生成一份 ≤1600px 的显示副本
//! （同样落在缓存目录，**绝不改写库里的原图**），TextView 只解码这份副本。
//!
//! 远程图片（`http(s)://`）在当前应用里没有 HttpClient，直接交给 GPUI 必然空白；
//! 这里为它们准备一张可见的占位图，提示与计数由阅读器负责。

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Component, Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ExtendedColorType, ImageEncoder, ImageReader, Rgba, RgbaImage};
use pulldown_cmark::{Event, Parser, Tag};

/// 静态图最大边超过该值就生成阅读用副本。
const STATIC_DISPLAY_THRESHOLD: u32 = 2048;
/// 阅读用副本的最大边。
const DISPLAY_MAX_EDGE: u32 = 1600;
/// 远程图片占位图（浅灰卡片）的文件名。
const REMOTE_PLACEHOLDER: &str = "remote-placeholder.jpg";

/// 首帧缓存目录：`<库根>/.fullfold/cache/reader-frames`。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn cache_dir(library_root: &Path) -> PathBuf {
    fullfold_core::meta_dir(library_root)
        .join("cache")
        .join("reader-frames")
}

/// 网页演示没有磁盘缓存。
#[cfg(target_family = "wasm")]
pub(crate) fn cache_dir(library_root: &Path) -> PathBuf {
    library_root.join(".fullfold").join("cache").join("reader-frames")
}

/// 解码百分号编码（`%20` 等），非法序列原样保留。
pub(crate) fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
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
            if let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 轻量安全拼接（不访问磁盘）：percent-decode 后拒绝绝对路径与 `..`。
/// 供 UI 的 `image_source` 每帧调用，避免在主线程反复 canonicalize。
pub(crate) fn safe_local_join(dir: &Path, dest: &str) -> Option<PathBuf> {
    let decoded = percent_decode(dest);
    let rel = Path::new(&decoded);
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
    {
        return None;
    }
    Some(dir.join(rel))
}

/// 严格解析正文里的本地图片路径：安全拼接后 canonicalize，
/// 校验最终文件确实位于条目目录内（含符号链接逃逸）。
pub(crate) fn safe_local_asset_path(dir: &Path, dest: &str) -> Option<PathBuf> {
    let joined = safe_local_join(dir, dest)?;
    let dir = dir.canonicalize().ok()?;
    let source = joined.canonicalize().ok()?;
    source.starts_with(&dir).then_some(source)
}

/// 严格解析正文里的本地图片路径（`safe_local_asset_path` 的语义别名）。
pub(crate) fn safe_local_image_path(dir: &Path, dest: &str) -> Option<PathBuf> {
    safe_local_asset_path(dir, dest)
}

/// 收集 Markdown 中所有本地图片目标（跳过 `http(s)://` 与 `data:`）。
pub(crate) fn collect_local_image_targets(markdown: &str) -> Vec<String> {
    let mut out = Vec::new();
    for event in Parser::new(markdown) {
        if let Event::Start(Tag::Image { dest_url, .. }) = event {
            let dest = dest_url.trim();
            if dest.is_empty()
                || dest.contains("://")
                || dest.starts_with("data:")
                || dest.starts_with('#')
            {
                continue;
            }
            if !out.iter().any(|seen| seen == dest) {
                out.push(dest.to_string());
            }
        }
    }
    out
}

/// 收集 Markdown 中所有远程图片目标（`http://` / `https://` / 协议相对 `//`）。
///
/// 这些地址在桌面端没有网络加载器，必须显式记录并给占位图，不能静默丢给 GPUI。
pub(crate) fn collect_remote_image_targets(markdown: &str) -> Vec<String> {
    let mut out = Vec::new();
    for event in Parser::new(markdown) {
        if let Event::Start(Tag::Image { dest_url, .. }) = event {
            let dest = dest_url.trim();
            let remote = dest.starts_with("http://")
                || dest.starts_with("https://")
                || dest.starts_with("//");
            if !remote {
                continue;
            }
            if !out.iter().any(|seen| seen == dest) {
                out.push(dest.to_string());
            }
        }
    }
    out
}

/// 图片文件头部记录的像素尺寸；只读头部，不解码像素。
#[cfg(not(target_family = "wasm"))]
fn image_max_edge(source: &Path) -> Option<u32> {
    let reader = ImageReader::open(source).ok()?.with_guessed_format().ok()?;
    let (width, height) = reader.into_dimensions().ok()?;
    Some(width.max(height))
}

/// 静态图是否需要生成 ≤1600px 的阅读副本。
#[cfg(not(target_family = "wasm"))]
fn oversized_static(source: &Path) -> bool {
    image_max_edge(source).is_some_and(|edge| edge > STATIC_DISPLAY_THRESHOLD)
}

/// 动图首帧缓存路径：源文件路径 + mtime + 长度共同做键，源图更新后自然换新。
#[cfg(not(target_family = "wasm"))]
fn frame_cache_path(cache_dir: &Path, source: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(source).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(web_time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    source.to_string_lossy().hash(&mut hasher);
    let key = hasher.finish();
    Some(cache_dir.join(format!(
        "{key:016x}-{modified}-{}.jpg",
        meta.len()
    )))
}

/// 唯一临时名 + 原子 rename 落盘，避免并发/重入互相覆盖；
/// 目标已存在（被另一任务写好）或本次写入失败时，都以「目标是否就绪」为准。
#[cfg(not(target_family = "wasm"))]
fn write_atomic(dest: &Path, bytes: &[u8]) -> bool {
    let unique = web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = dest.with_file_name(format!(
        ".{}.{}.{}.tmp",
        dest.file_name().and_then(|n| n.to_str()).unwrap_or("frame"),
        std::process::id(),
        unique
    ));
    if std::fs::write(&tmp, bytes).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return dest.is_file();
    }
    if std::fs::rename(&tmp, dest).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return dest.is_file();
    }
    true
}

/// 生成（或复用）阅读用静态图：动图取首帧、静态大图整图缩放，统一落成 ≤1600px JPEG。
/// 解码失败返回 `None`，调用方回退原图。
#[cfg(not(target_family = "wasm"))]
fn ensure_static_frame(source: &Path, cache_dir: &Path) -> Option<PathBuf> {
    let dest = frame_cache_path(cache_dir, source)?;
    if dest.is_file() {
        return Some(dest);
    }
    // 只解首帧（多帧格式也只读第一帧），再缩放到阅读区合适的尺寸。
    let reader = ImageReader::open(source).ok()?.with_guessed_format().ok()?;
    let image = reader.decode().ok()?;
    let image = if image.width().max(image.height()) > DISPLAY_MAX_EDGE {
        image.thumbnail(DISPLAY_MAX_EDGE, DISPLAY_MAX_EDGE)
    } else {
        image
    };
    // 动图常带透明区：先叠到浅色阅读底，避免 JPEG 把透明压成纯黑。
    let rgba: RgbaImage = image.to_rgba8();
    let mut canvas = RgbaImage::from_pixel(
        rgba.width(),
        rgba.height(),
        Rgba([244, 244, 246, 255]),
    );
    image::imageops::overlay(&mut canvas, &rgba, 0, 0);
    let rgb = DynamicImage::ImageRgba8(canvas).to_rgb8();
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 84)
        .write_image(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            ExtendedColorType::Rgb8,
        )
        .ok()?;
    std::fs::create_dir_all(cache_dir).ok()?;
    write_atomic(&dest, &bytes).then_some(dest)
}

/// 一次载入的图片预处理计划。
pub(crate) enum HydratePlan {
    /// 没有需要解码缩放的图片（命中缓存或普通尺寸），映射可同步生成、首帧直接上屏。
    Ready(HashMap<String, PathBuf>),
    /// 存在需要解码的动图 / 超大静态图，必须放后台，完成前先别切正文。
    Pending,
}

/// 扫描正文里的本地图片，返回已命中缓存的映射，以及是否还有图片需要现解码。
///
/// 只做路径解析与文件头读取（尺寸），不解码像素；因此可以在 UI 线程同步调用。
/// 网页演示不做动图首帧预处理：正文图片本来就是静态资源。
#[cfg(target_family = "wasm")]
pub(crate) fn plan(_markdown: &str, _dir: &Path, _cache_dir: &Path) -> HydratePlan {
    HydratePlan::Ready(HashMap::new())
}

/// 网页演示没有需要后台生成的图片副本。
#[cfg(target_family = "wasm")]
pub(crate) fn hydrate(
    _markdown: &str,
    _dir: &Path,
    _cache_dir: &Path,
) -> HashMap<String, PathBuf> {
    HashMap::new()
}

#[cfg(not(target_family = "wasm"))]
fn scan_local_overrides(
    markdown: &str,
    dir: &Path,
    cache_dir: &Path,
) -> (HashMap<String, PathBuf>, bool) {
    let mut out = HashMap::new();
    let mut pending = false;
    for dest in collect_local_image_targets(markdown) {
        let Some(source) = safe_local_image_path(dir, &dest) else {
            continue;
        };
        if !source.is_file() {
            continue;
        }
        let ext = source
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        let animated = crate::is_animated_ext(ext);
        if !animated && !oversized_static(&source) {
            continue;
        }
        match frame_cache_path(cache_dir, &source) {
            Some(cached) if cached.is_file() => {
                out.insert(dest, cached);
            }
            Some(_) => pending = true,
            None => {}
        }
    }
    (out, pending)
}

/// 规划一次正文载入：能同步就绪就返回完整映射，需要解码则交给后台。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn plan(markdown: &str, dir: &Path, cache_dir: &Path) -> HydratePlan {
    let (mut overrides, pending) = scan_local_overrides(markdown, dir, cache_dir);
    if pending {
        return HydratePlan::Pending;
    }
    add_remote_placeholders(markdown, cache_dir, &mut overrides);
    HydratePlan::Ready(overrides)
}

/// 扫描期间是否确实有图片需要现解码（动图首帧 / 超 2048px 且未命中缓存的静态图）。
#[cfg(test)]
#[cfg(not(target_family = "wasm"))]
fn needs_preprocess(markdown: &str, dir: &Path, cache_dir: &Path) -> bool {
    scan_local_overrides(markdown, dir, cache_dir).1
}

/// 远程图片在当前应用里没有网络加载器：为正文里每个远程地址准备同一张可见占位图。
#[cfg(not(target_family = "wasm"))]
fn add_remote_placeholders(
    markdown: &str,
    cache_dir: &Path,
    overrides: &mut HashMap<String, PathBuf>,
) {
    let remote = collect_remote_image_targets(markdown);
    if remote.is_empty() {
        return;
    }
    let Some(placeholder) = ensure_remote_placeholder(cache_dir) else {
        return;
    };
    for dest in remote {
        overrides.insert(dest, placeholder.clone());
    }
}

/// 生成（或复用）远程图片占位图：640×360 浅灰卡片 + 细边框，替代纯空白。
#[cfg(not(target_family = "wasm"))]
fn ensure_remote_placeholder(cache_dir: &Path) -> Option<PathBuf> {
    let dest = cache_dir.join(REMOTE_PLACEHOLDER);
    if dest.is_file() {
        return Some(dest);
    }
    let (width, height) = (640u32, 360u32);
    let mut canvas = RgbaImage::from_pixel(width, height, Rgba([237, 239, 243, 255]));
    let border = Rgba([206, 211, 219, 255]);
    for x in 0..width {
        canvas.put_pixel(x, 0, border);
        canvas.put_pixel(x, height - 1, border);
    }
    for y in 0..height {
        canvas.put_pixel(0, y, border);
        canvas.put_pixel(width - 1, y, border);
    }
    // 中间画一个简洁的「山峰 + 太阳」图形，注明这是图片占位而非加载失败。
    let glyph = Rgba([176, 183, 194, 255]);
    fn draw_mountain(canvas: &mut RgbaImage, left: u32, right: u32, peak_y: u32, color: Rgba<u8>) {
        let mid = (left + right) / 2;
        let half = ((right - left) / 2).max(1);
        for x in left..=right {
            let rise = half.saturating_sub(mid.abs_diff(x)) * (250 - peak_y) / half;
            for y in (250 - rise)..250 {
                canvas.put_pixel(x, y, color);
            }
        }
    }
    draw_mountain(&mut canvas, 180, 340, 205, glyph);
    draw_mountain(&mut canvas, 300, 470, 228, glyph);
    for y in 115..155u32 {
        for x in 390..430u32 {
            let dx = x as i32 - 410;
            let dy = y as i32 - 135;
            if dx * dx + dy * dy <= 20 * 20 {
                canvas.put_pixel(x, y, glyph);
            }
        }
    }
    let rgb = DynamicImage::ImageRgba8(canvas).to_rgb8();
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 86)
        .write_image(
            rgb.as_raw(),
            rgb.width(),
            rgb.height(),
            ExtendedColorType::Rgb8,
        )
        .ok()?;
    std::fs::create_dir_all(cache_dir).ok()?;
    write_atomic(&dest, &bytes).then_some(dest)
}

/// 为文章正文生成「图片 URI -> 阅读用缓存图」映射：
/// 动图取静态首帧、超 2048px 的静态大图缩放为 ≤1600px 副本、远程图给占位图。
#[cfg(not(target_family = "wasm"))]
pub(crate) fn hydrate(
    markdown: &str,
    dir: &Path,
    cache_dir: &Path,
) -> HashMap<String, PathBuf> {
    let mut out = HashMap::new();
    for dest in collect_local_image_targets(markdown) {
        let Some(source) = safe_local_image_path(dir, &dest) else {
            continue;
        };
        if !source.is_file() {
            continue;
        }
        let ext = source
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        let animated = crate::is_animated_ext(ext);
        if !animated && !oversized_static(&source) {
            continue;
        }
        if let Some(frame) = ensure_static_frame(&source, cache_dir) {
            out.insert(dest, frame);
        }
    }
    add_remote_placeholders(markdown, cache_dir, &mut out);
    out
}

#[cfg(test)]
mod tests {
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
}
