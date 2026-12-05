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
use std::path::{Path, PathBuf};

use image::{ExtendedColorType, ImageEncoder};
use image::codecs::jpeg::JpegEncoder;
use pulldown_cmark::{Event, Parser, Tag};

/// 首帧缓存目录：`<库根>/.fullfold/cache/reader-frames`。
pub(crate) fn cache_dir(library_root: &Path) -> PathBuf {
    fullfold_core::meta_dir(library_root)
        .join("cache")
        .join("reader-frames")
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
    // image::open 对多帧格式只解出第一帧，不会把全部帧读进内存。
    let image = image::open(source).ok()?;
    let image = if image.width().max(image.height()) > 1600 {
        image.thumbnail(1600, 1600)
    } else {
        image
    }
    .to_rgb8();
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 84)
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            ExtendedColorType::Rgb8,
        )
        .ok()?;
    std::fs::create_dir_all(cache_dir).ok()?;
    let tmp = dest.with_extension("jpg.tmp");
    std::fs::write(&tmp, &bytes).ok()?;
    std::fs::rename(&tmp, &dest).ok()?;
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
        let source = dir.join(&dest);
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
