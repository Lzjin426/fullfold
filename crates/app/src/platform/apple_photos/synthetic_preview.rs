//! 合成 PhotoKit 预览 JPEG 生成（devtools 合成数据与单元测试共用的真实生成路径）。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, ImageEncoder};

use super::ThumbOutcome;
use super::preview_cache::expected_preview_target_max_dim;

/// 合成预览：目标与校验共用 [`expected_preview_target_max_dim`]，输出最长边必须达成目标。
/// 有效正尺寸以原图尺寸为源（不放大小图）；任一维为 0/无效时目标回退默认 1024，
/// 并显式构造最长边 >= 目标的有效源，避免旧固定源小于目标导致永久无法复用。
pub(crate) fn preview_jpeg(
    local_id: &str,
    width: u32,
    height: u32,
    cancel: Option<Arc<AtomicBool>>,
) -> ThumbOutcome {
    if cancel.as_deref().is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return ThumbOutcome::Canceled;
    }
    let target_long = expected_preview_target_max_dim(width, height);
    let (source_w, source_h) = preview_source_dims(width, height, target_long);
    match synth_jpeg(local_id, source_w, source_h, target_long) {
        Some(bytes) => ThumbOutcome::Ready(bytes),
        None => ThumbOutcome::Failed("合成预览编码失败".into()),
    }
}

/// 生成源尺寸：有效正尺寸按原图；无效尺寸构造最长边等于目标的 4:3 合法源，
/// 保证不放大小图的 `synth_jpeg` 也能产出满足校验的预览。
fn preview_source_dims(width: u32, height: u32, target_long: u32) -> (u32, u32) {
    if width > 0 && height > 0 {
        return (width, height);
    }
    let long = target_long.max(1);
    let short = (long.saturating_mul(3) / 4).max(1);
    (long, short)
}

fn scaled_size(width: u32, height: u32, target_long: u32) -> (u32, u32) {
    let width = width.max(1);
    let height = height.max(1);
    let target = target_long.clamp(16, 4096);
    let long = width.max(height);
    if long <= target {
        return (width, height);
    }
    let sw = (u64::from(width) * u64::from(target) / u64::from(long)).max(1) as u32;
    let sh = (u64::from(height) * u64::from(target) / u64::from(long)).max(1) as u32;
    (sw.min(target.max(1)), sh.min(target.max(1)))
}

pub(super) fn synth_jpeg(
    local_id: &str,
    width: u32,
    height: u32,
    target_long: u32,
) -> Option<Vec<u8>> {
    let (w, h) = scaled_size(width, height, target_long);
    let mut hash = 2_166_136_261u32;
    for byte in local_id.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(16_777_619);
    }
    let red = 70 + (hash & 0x7f) as u8;
    let green = 70 + ((hash >> 8) & 0x7f) as u8;
    let blue = 70 + ((hash >> 16) & 0x7f) as u8;
    let mut image = image::RgbImage::from_pixel(w, h, image::Rgb([red, green, blue]));
    if w > 2 && h > 2 {
        let marker = image::Rgb([255u8.saturating_sub(red), 255 - green.min(180), 40]);
        for y in 0..(h / 12).max(1).min(h) {
            for x in 0..(w / 12).max(1).min(w) {
                image.put_pixel(x, y, marker);
            }
        }
    }
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, 86)
        .write_image(image.as_raw(), w, h, ExtendedColorType::Rgb8)
        .ok()?;
    Some(bytes)
}
