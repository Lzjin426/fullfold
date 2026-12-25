//! 缩略图缓存：长边 256/512/1024，不透明图输出 JPEG 80，真透明图输出带 alpha 的无损 PNG，
//! 键含版本段、sha256 与源文件 mtime。

use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::{DynamicImage, ExtendedColorType, ImageEncoder, ImageReader, RgbaImage};

use crate::api::{CoreError, Result};
use crate::meta;
use crate::thumb_names::{self, CacheFormat};
use crate::util::atomic_write;

const JPEG_QUALITY: u8 = 80;

/// 已编码缩略图/预览图的字节、像素尺寸与真实格式。
///
/// 供缩略图缓存路径与 catalog 512px 预览共用同一套解码、方向、透明检测与编码逻辑，
/// 避免出现第二套图像实现。
#[derive(Debug, Clone)]
pub(crate) struct EncodedThumb {
    /// 编码后的完整图片字节。
    pub(crate) bytes: Vec<u8>,
    /// 缩略图像素宽。
    pub(crate) width: u32,
    /// 缩略图像素高。
    pub(crate) height: u32,
    /// 实际编码格式（JPEG 或 PNG）。
    pub(crate) format: CacheFormat,
}

/// 文章卡片横幅宽高比（宽:高 = 2.5:1）。
pub(crate) const CARD_ASPECT: f32 = 2.5;

/// 需要竖裁时返回 (top, height)；横向封面返回 None。
pub(crate) fn cover_band(width: u32, height: u32, aspect: f32) -> Option<(u32, u32)> {
    let band = ((width as f32 / aspect).round() as u32).clamp(1, height);
    (height > band + 1).then_some(((height - band) / 2, band))
}

fn cache_path_for(
    root: &Path,
    key: &str,
    mtime: i64,
    px: u32,
    format: CacheFormat,
) -> PathBuf {
    crate::util::meta_dir(root)
        .join("cache")
        .join("thumbs")
        .join(thumb_names::encode(key, mtime, px, false, format))
}

fn card_cover_path_for(root: &Path, key: &str, mtime: i64, format: CacheFormat) -> PathBuf {
    crate::util::meta_dir(root)
        .join("cache")
        .join("thumbs")
        .join(thumb_names::encode_card_cover(
            key,
            mtime,
            thumb_names::CARD_COVER_WIDTH,
            format,
        ))
}

/// 读取或生成文章卡片 2.5:1 居中横幅封面缓存（从预览源原件裁带后再按卡片宽度缩放）。
///
/// 与普通缩略图键空间分离（`-card2-1024`）：旧 `-card512` 缓存不会命中，
/// 首次显示时按需重建；横向封面不裁、小图不放大、真透明封面仍输出 PNG。
pub(crate) fn ensure_card_cover(
    root: &Path,
    original: &Path,
    key: &str,
    mtime: i64,
) -> Result<PathBuf> {
    let png_path = card_cover_path_for(root, key, mtime, CacheFormat::Png);
    let jpg_path = card_cover_path_for(root, key, mtime, CacheFormat::Jpeg);
    if read_cached(&png_path, CacheFormat::Png).is_some() {
        return Ok(png_path);
    }
    if read_cached(&jpg_path, CacheFormat::Jpeg).is_some() {
        return Ok(jpg_path);
    }

    let lock = lock_for(&jpg_path);
    let _guard = lock
        .lock()
        .map_err(|_| CoreError::Locked("缩略图锁被污染".to_string()))?;
    if read_cached(&png_path, CacheFormat::Png).is_some() {
        return Ok(png_path);
    }
    if read_cached(&jpg_path, CacheFormat::Jpeg).is_some() {
        return Ok(jpg_path);
    }

    let encoded = encode_card_cover(original)?;
    let path = match encoded.format {
        CacheFormat::Png => &png_path,
        CacheFormat::Jpeg => &jpg_path,
    };
    atomic_write(path, &encoded.bytes)?;
    Ok(path.clone())
}

/// 从原件生成文章卡片横幅封面：先按 `CARD_ASPECT` 居中裁带（横图整张保留），
/// 再按 `CARD_COVER_WIDTH` 目标宽度等比缩小（绝不放大超过原图）；真透明输出 PNG，否则 JPEG 80。
fn encode_card_cover(original: &Path) -> Result<EncodedThumb> {
    let image = decode_source(original)?;
    let (width, height) = (image.width(), image.height());
    let (top, band_h) = cover_band(width, height, CARD_ASPECT).unwrap_or((0, height));
    let target = thumb_names::CARD_COVER_WIDTH.min(width);
    if image_has_transparency(&image) {
        let rgba = image.to_rgba8();
        let cropped = image::imageops::crop_imm(&rgba, 0, top, width, band_h).to_image();
        let cover = resize_transparent(cropped, target);
        let (cover_w, cover_h) = cover.dimensions();
        let mut bytes = Vec::new();
        PngEncoder::new(&mut bytes)
            .write_image(
                cover.as_raw(),
                cover_w,
                cover_h,
                ExtendedColorType::Rgba8,
            )
            .map_err(|e| CoreError::Unsupported(format!("PNG 编码失败：{e}")))?;
        return Ok(EncodedThumb {
            bytes,
            width: cover_w,
            height: cover_h,
            format: CacheFormat::Png,
        });
    }

    let cropped = image.crop_imm(0, top, width, band_h);
    let cover = if width > target {
        cropped.thumbnail(target, target)
    } else {
        cropped
    }
    .to_rgb8();
    let (cover_w, cover_h) = cover.dimensions();
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, JPEG_QUALITY)
        .write_image(
            cover.as_raw(),
            cover_w,
            cover_h,
            ExtendedColorType::Rgb8,
        )
        .map_err(|e| CoreError::Unsupported(format!("JPEG 编码失败：{e}")))?;
    Ok(EncodedThumb {
        bytes,
        width: cover_w,
        height: cover_h,
        format: CacheFormat::Jpeg,
    })
}

/// 同步生成缩略图；同一路径并发调用串行化。
pub(crate) fn ensure(
    root: &Path,
    original: &Path,
    sha256: &str,
    mtime: i64,
    px: u32,
) -> Result<PathBuf> {
    let target = thumb_names::normalize_px(px);
    let encoded = ensure_encoded(root, original, sha256, mtime, target)?;
    Ok(cache_path_for(root, sha256, mtime, target, encoded.format))
}

/// 读取或生成缩略图字节（先查 PNG、再查 JPEG 缓存；缺失或损坏则重新编码并写入缓存）。
pub(crate) fn ensure_encoded(
    root: &Path,
    original: &Path,
    key: &str,
    mtime: i64,
    px: u32,
) -> Result<EncodedThumb> {
    let target = thumb_names::normalize_px(px);
    let jpg_path = cache_path_for(root, key, mtime, target, CacheFormat::Jpeg);
    let png_path = cache_path_for(root, key, mtime, target, CacheFormat::Png);
    if let Some(cached) = read_cached(&png_path, CacheFormat::Png) {
        return Ok(cached);
    }
    if let Some(cached) = read_cached(&jpg_path, CacheFormat::Jpeg) {
        return Ok(cached);
    }

    let lock = lock_for(&jpg_path);
    let _guard = lock
        .lock()
        .map_err(|_| CoreError::Locked("缩略图锁被污染".to_string()))?;
    if let Some(cached) = read_cached(&png_path, CacheFormat::Png) {
        return Ok(cached);
    }
    if let Some(cached) = read_cached(&jpg_path, CacheFormat::Jpeg) {
        return Ok(cached);
    }

    let encoded = encode_thumbnail(original, target)?;
    let path = match encoded.format {
        CacheFormat::Png => &png_path,
        CacheFormat::Jpeg => &jpg_path,
    };
    atomic_write(path, &encoded.bytes)?;
    Ok(encoded)
}

/// 直接编码缩略图（不读写缓存）：长边不超过 `target`，小图不放大；真透明输出 PNG，否则输出 JPEG 80。
pub(crate) fn encode_thumbnail(original: &Path, target: u32) -> Result<EncodedThumb> {
    let image = decode_source(original)?;
    if image_has_transparency(&image) {
        let rgba = image.to_rgba8();
        let thumbnail = resize_transparent(rgba, target);
        let (width, height) = thumbnail.dimensions();
        let mut bytes = Vec::new();
        PngEncoder::new(&mut bytes)
            .write_image(
                thumbnail.as_raw(),
                width,
                height,
                ExtendedColorType::Rgba8,
            )
            .map_err(|e| CoreError::Unsupported(format!("PNG 编码失败：{e}")))?;
        return Ok(EncodedThumb {
            bytes,
            width,
            height,
            format: CacheFormat::Png,
        });
    }

    let thumbnail = if image.width().max(image.height()) > target {
        image.thumbnail(target, target)
    } else {
        image
    }
    .to_rgb8();
    let (width, height) = thumbnail.dimensions();
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, JPEG_QUALITY)
        .write_image(
            thumbnail.as_raw(),
            width,
            height,
            ExtendedColorType::Rgb8,
        )
        .map_err(|e| CoreError::Unsupported(format!("JPEG 编码失败：{e}")))?;
    Ok(EncodedThumb {
        bytes,
        width,
        height,
        format: CacheFormat::Jpeg,
    })
}

/// 读取已缓存的缩略图；文件缺失、不可读或图片头损坏都视为缓存未命中。
fn read_cached(path: &Path, format: CacheFormat) -> Option<EncodedThumb> {
    if !path.is_file() {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let reader = ImageReader::new(Cursor::new(bytes.as_slice()))
        .with_guessed_format()
        .ok()?;
    let (width, height) = reader.into_dimensions().ok()?;
    Some(EncodedThumb {
        bytes,
        width,
        height,
        format,
    })
}

/// 解码缩略图源：常规位图走 `image` 并应用 EXIF 方向；SVG（如 Quiet 直接拿原图）用 resvg 栅格化后解码，
/// 保留透明通道，避免 Quiet SVG 缩略图生成失败或落成黑底。
fn decode_source(original: &Path) -> Result<DynamicImage> {
    match image::open(original) {
        Ok(image) => {
            let orientation = meta::orientation(original);
            Ok(meta::apply_orientation(image, orientation))
        }
        Err(err) => {
            let ext = original
                .extension()
                .and_then(|ext| ext.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            // 先按扩展名或头部 64KB 嗅探 SVG，坏文件/超大非 SVG 不整文件读入内存。
            if ext != "svg" && !source_looks_like_svg(original) {
                return Err(CoreError::Corrupt(format!(
                    "无法解码 {}：{err}",
                    original.display()
                )));
            }
            let bytes = std::fs::read(original)
                .map_err(|_| CoreError::Corrupt(format!("无法解码 {}：{err}", original.display())))?;
            let raster = crate::render::rasterize_svg(&bytes)?;
            image::load_from_memory_with_format(&raster.png, image::ImageFormat::Png).map_err(|e| {
                CoreError::Corrupt(format!("无法解码 {}：{e}", original.display()))
            })
        }
    }
}

/// 只读文件头 64KB 判断 SVG 文档（容忍 BOM、XML 声明、DOCTYPE 与注释）。
fn source_looks_like_svg(original: &Path) -> bool {
    use std::io::Read;
    let Ok(mut file) = std::fs::File::open(original) else {
        return false;
    };
    let mut head = vec![0u8; 64 * 1024];
    let mut filled = 0usize;
    while filled < head.len() {
        match file.read(&mut head[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(_) => return false,
        }
    }
    head.truncate(filled);
    crate::render::looks_like_svg(&head)
}

/// 图像是否含有真实透明像素；仅有 alpha 通道但全为不透明时仍走 JPEG。
///
/// 满版不透明 SVG 栅格化后底边常有 1px 抗锯齿半透明（约 0.15% 像素 alpha≈192），
/// 不应仅因极少量近不透明边缘就把整张图改存 PNG；判定规则：存在全透明像素，
/// 或非不透明像素占比达到 0.5%。
fn image_has_transparency(image: &DynamicImage) -> bool {
    use image::ColorType;
    match image.color() {
        ColorType::La8 => image.as_luma_alpha8().is_some_and(|buf| {
            alpha_is_transparent(buf.pixels().map(|pixel| u32::from(pixel.0[1])), 255)
        }),
        ColorType::Rgba8 => image.as_rgba8().is_some_and(|buf| {
            alpha_is_transparent(buf.pixels().map(|pixel| u32::from(pixel.0[3])), 255)
        }),
        ColorType::La16 => image.as_luma_alpha16().is_some_and(|buf| {
            alpha_is_transparent(buf.pixels().map(|pixel| u32::from(pixel.0[1])), 65535)
        }),
        ColorType::Rgba16 => image.as_rgba16().is_some_and(|buf| {
            alpha_is_transparent(buf.pixels().map(|pixel| u32::from(pixel.0[3])), 65535)
        }),
        ColorType::Rgba32F => image.as_rgba32f().is_some_and(|buf| {
            alpha_is_transparent(
                buf.pixels()
                    .map(|pixel| (pixel.0[3].clamp(0.0, 1.0) * 255.0).round() as u32),
                255,
            )
        }),
        _ => false,
    }
}

fn alpha_is_transparent<I: Iterator<Item = u32>>(alphas: I, max: u32) -> bool {
    let mut total = 0u64;
    let mut non_opaque = 0u64;
    let mut has_zero = false;
    for alpha in alphas {
        total += 1;
        if alpha == 0 {
            has_zero = true;
        }
        if alpha < max {
            non_opaque += 1;
        }
    }
    if total == 0 {
        return false;
    }
    has_zero || non_opaque * 200 >= total
}

/// 透明图缩放：先预乘 alpha 再采样，避免透明像素的隐藏 RGB / 黑底渗入边缘产生黑边或彩边；
/// 缩放维度与 `DynamicImage::thumbnail` 一致，缩放后还原直通 alpha。
fn resize_transparent(mut rgba: RgbaImage, target: u32) -> RgbaImage {
    let (width, height) = rgba.dimensions();
    if width.max(height) <= target {
        return rgba;
    }
    let (new_width, new_height) = fit_dimensions(width, height, target);
    for pixel in rgba.pixels_mut() {
        let alpha = u32::from(pixel.0[3]);
        if alpha == 255 {
            continue;
        }
        if alpha == 0 {
            pixel.0[0] = 0;
            pixel.0[1] = 0;
            pixel.0[2] = 0;
        } else {
            for channel in 0..3 {
                pixel.0[channel] =
                    ((u32::from(pixel.0[channel]) * alpha + 127) / 255) as u8;
            }
        }
    }
    let mut resized = image::imageops::thumbnail(&rgba, new_width, new_height);
    for pixel in resized.pixels_mut() {
        let alpha = u32::from(pixel.0[3]);
        if alpha == 0 {
            pixel.0[0] = 0;
            pixel.0[1] = 0;
            pixel.0[2] = 0;
        } else if alpha < 255 {
            for channel in 0..3 {
                pixel.0[channel] = ((u32::from(pixel.0[channel]) * 255 + alpha / 2) / alpha)
                    .min(255) as u8;
            }
        }
    }
    resized
}

/// 与 `image` crate 内部 `resize_dimensions(.., fill = false)` 相同的等比适配算法。
fn fit_dimensions(width: u32, height: u32, target: u32) -> (u32, u32) {
    let width_ratio = f64::from(target) / f64::from(width);
    let height_ratio = f64::from(target) / f64::from(height);
    let ratio = width_ratio.min(height_ratio);
    let scaled_w = ((f64::from(width) * ratio).round() as u64).max(1);
    let scaled_h = ((f64::from(height) * ratio).round() as u64).max(1);
    (scaled_w as u32, scaled_h as u32)
}

fn lock_for(path: &Path) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>> = OnceLock::new();
    let mut locks = LOCKS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    locks
        .entry(path.to_path_buf())
        .or_insert_with(|| Arc::new(Mutex::new(())))
        .clone()
}

#[cfg(test)]
mod tests {
    use super::{CARD_ASPECT, cover_band};

    #[test]
    fn tall_covers_crop_to_a_center_band() {
        // 1080×1440 竖版封面裁成 2.5:1 横幅：保留中间内容，不取顶部白边。
        assert_eq!(cover_band(1080, 1440, CARD_ASPECT), Some((504, 432)));
        // 比卡片更宽的封面不需要裁；16:9 在 2.5:1 卡里仍要上下各裁一点。
        assert_eq!(cover_band(1920, 700, CARD_ASPECT), None);
        assert_eq!(cover_band(1920, 1080, CARD_ASPECT), Some((156, 768)));
        // 极小图不能裁出 0 高度。
        assert_eq!(cover_band(10, 4, CARD_ASPECT), None);
        // 1240×3920 长图：居中 1240×496 横幅（再缩到 1024 宽）。
        assert_eq!(cover_band(1240, 3920, CARD_ASPECT), Some((1712, 496)));
    }
}
