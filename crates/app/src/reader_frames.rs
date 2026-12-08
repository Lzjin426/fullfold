//! 阅读区动图静态首帧缓存。
//!
//! GPUI 的图片解码会把 GIF/WebP/APNG 的全部帧一次性读入内存；正文里只要有一张
//! 长动图就可能占用数百 MB。这里在文章载入时把本地动图解码为**首帧 JPEG**，
//! 写入库内 `.fullfold/cache/reader-frames/`（旧库 `.tuxia` 同样由 core 的
//! `meta_dir` 兼容），TextView 的 `image_source` 命中后改用静态图。
//!
//! 只处理正文里明确出现的本地图片；远程 URL 仍交给 TextView 原样加载。

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Component, Path, PathBuf};

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ExtendedColorType, ImageEncoder, ImageReader, Rgba, RgbaImage};
use pulldown_cmark::{Event, Parser, Tag};

/// 首帧缓存目录：`<库根>/.fullfold/cache/reader-frames`。
pub(crate) fn cache_dir(library_root: &Path) -> PathBuf {
    fullfold_core::meta_dir(library_root)
        .join("cache")
        .join("reader-frames")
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

/// 严格解析正文里的本地附件路径（图片、视频）：安全拼接后 canonicalize，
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

/// 动图首帧缓存路径：源文件路径 + mtime + 长度共同做键，源图更新后自然换新。
fn frame_cache_path(cache_dir: &Path, source: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(source).ok()?;
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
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

/// 生成（或复用）动图首帧 JPEG；解码失败返回 `None`，调用方回退原图。
fn ensure_static_frame(source: &Path, cache_dir: &Path) -> Option<PathBuf> {
    let dest = frame_cache_path(cache_dir, source)?;
    if dest.is_file() {
        return Some(dest);
    }
    // 只解首帧（多帧格式也只读第一帧），再缩放到阅读区合适的尺寸。
    let reader = ImageReader::open(source).ok()?.with_guessed_format().ok()?;
    let image = reader.decode().ok()?;
    let image = if image.width().max(image.height()) > 1600 {
        image.thumbnail(1600, 1600)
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
    // 唯一临时名 + 原子 rename，避免并发/重入互相覆盖；若目标已被另一任务写好则直接复用。
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = dest.with_file_name(format!(
        ".{}.{}.{}.tmp",
        dest.file_name().and_then(|n| n.to_str()).unwrap_or("frame"),
        std::process::id(),
        unique
    ));
    if std::fs::write(&tmp, &bytes).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return dest.is_file().then_some(dest);
    }
    if std::fs::rename(&tmp, &dest).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return dest.is_file().then_some(dest);
    }
    Some(dest)
}

/// 为文章正文生成「动图 URI -> 静态首帧路径」映射；非动图不进入映射。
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
        let ext = source
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        if !crate::is_animated_ext(ext) || !source.is_file() {
            continue;
        }
        if let Some(frame) = ensure_static_frame(&source, cache_dir) {
            out.insert(dest, frame);
        }
    }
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
    fn hydrate_turns_local_gif_into_static_jpeg() {
        let base = std::env::temp_dir().join(format!(
            "fullfold-reader-frames-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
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
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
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
}
