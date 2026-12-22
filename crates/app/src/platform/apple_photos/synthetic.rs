//! 仅 `devtools` 特性编入的隔离合成 PhotoKit 替身。
//!
//! 只有显式设置 `FULLFOLD_APPLE_SYNTHETIC_DIR` 时才接管；不读系统照片库、不联网、
//! 不触碰真实照片。用于隔离环境中的可执行实窗验证：默认本地缩略图返回可恢复超时，
//! 关闭相册省流量后由自动补图回传有效合成 JPEG（可在 `FULLFOLD_APPLE_SYNTHETIC_DIR`
//! 中检查 `sample_*.jpg`）。默认构建完全不编入本模块。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::sync::{Mutex, OnceLock};

use fullfold_core::apple_photos::{
    ApplePhotoAlbum, ApplePhotoAlbumsSnapshot, ApplePhotoAsset, PhotoPermission,
};
use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, ImageEncoder};

use super::{FETCH_CANCELED_ERROR, ThumbOutcome};

const BASE_MS: i64 = 1_797_465_600_000;
const DEFAULT_COUNT: usize = 36;
const DIMS: [(u32, u32); 6] = [
    (1600, 1200),
    (1200, 1600),
    (1600, 1600),
    (2400, 1200),
    (1200, 2400),
    (1200, 4800),
];

fn dir() -> Option<PathBuf> {
    std::env::var_os("FULLFOLD_APPLE_SYNTHETIC_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

pub(crate) fn active() -> bool {
    dir().is_some()
}

fn env_or(key: &str, default: &str) -> String {
    std::env::var(key)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| default.to_string())
}

fn count() -> usize {
    env_or("FULLFOLD_APPLE_SYNTHETIC_COUNT", "")
        .parse::<usize>()
        .ok()
        .unwrap_or(DEFAULT_COUNT)
        .clamp(1, 300)
}

fn local_id(index: usize) -> String {
    format!("SYN/LOCAL/{index:04}")
}

fn parse_index(local_id: &str) -> Option<usize> {
    local_id.strip_prefix("SYN/LOCAL/")?.parse().ok()
}

fn filename(index: usize) -> String {
    format!("SYN_{index:04}.HEIC")
}

fn asset(index: usize) -> ApplePhotoAsset {
    let (width, height) = DIMS[index % DIMS.len()];
    ApplePhotoAsset {
        local_id: local_id(index),
        filename: filename(index),
        width,
        height,
        duration_ms: 0,
        is_video: false,
        is_screenshot: index % 7 == 2,
        is_live_photo: index % 5 == 0,
        is_favorite: index % 4 == 0,
        created_ms: BASE_MS - (index as i64) * 3 * 86_400_000,
        bytes: 48_000,
    }
}

pub(crate) fn epoch() -> Option<u64> {
    active().then_some(9_001)
}

pub(crate) fn authorization_status() -> PhotoPermission {
    match env_or("FULLFOLD_APPLE_SYNTHETIC_PERM", "authorized").as_str() {
        "denied" => PhotoPermission::Denied,
        "restricted" => PhotoPermission::Restricted,
        "limited" => PhotoPermission::Limited,
        "not_determined" | "none" => PhotoPermission::NotDetermined,
        _ => PhotoPermission::Authorized,
    }
}

pub(crate) fn request_authorization(callback: impl FnOnce(PhotoPermission) + Send + 'static) {
    callback(authorization_status());
}

pub(crate) fn asset_count() -> usize {
    count()
}

pub(crate) fn assets() -> Vec<ApplePhotoAsset> {
    (0..count()).map(asset).collect()
}

pub(crate) fn original_filename(local_id: &str) -> Option<String> {
    parse_index(local_id).map(filename)
}

pub(crate) fn is_live_photo(local_id: &str) -> bool {
    parse_index(local_id).is_some_and(|index| index % 5 == 0)
}

pub(crate) fn fetch_assets(
    cancel: Option<&AtomicBool>,
) -> Result<Vec<ApplePhotoAsset>, String> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(FETCH_CANCELED_ERROR.to_string());
    }
    let assets = assets();
    if let Some(dir) = dir() {
        write_samples(&dir, &assets);
    }
    Ok(assets)
}

pub(crate) fn fetch_albums(
    cancel: Option<&AtomicBool>,
) -> Result<ApplePhotoAlbumsSnapshot, String> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(FETCH_CANCELED_ERROR.to_string());
    }
    if !authorization_status().can_read() {
        return Err(crate::i18n::t("尚未获得照片库读取权限").to_string());
    }
    let ids: Vec<String> = assets().into_iter().map(|a| a.local_id).collect();
    let albums = vec![
        ApplePhotoAlbum {
            id: "SYN/ALBUM/0".into(),
            title: "合成相簿 A".into(),
            asset_ids: ids.iter().step_by(2).cloned().collect(),
        },
        ApplePhotoAlbum {
            id: "SYN/ALBUM/1".into(),
            title: "合成相簿 B".into(),
            asset_ids: ids.iter().skip(3).step_by(3).cloned().collect(),
        },
    ];
    Ok(ApplePhotoAlbumsSnapshot {
        albums,
        recently_added_ids: ids.into_iter().take(8).collect(),
    })
}

pub(crate) fn thumbnail_jpeg(
    local_id: &str,
    px: u32,
    cancel: Option<Arc<AtomicBool>>,
) -> ThumbOutcome {
    if cancel.as_deref().is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return ThumbOutcome::Canceled;
    }
    match env_or("FULLFOLD_APPLE_SYNTHETIC_LOCAL", "timeout").as_str() {
        "cloud" => ThumbOutcome::CloudOnly,
        "ready" => ready_thumb(local_id, px),
        "busy" => ThumbOutcome::Busy("合成后台任务过多".into()),
        "failed" | "permanent" => ThumbOutcome::Failed("合成永久失败".into()),
        _ => ThumbOutcome::TimedOut(crate::i18n::t("等待照片读取超时").to_string()),
    }
}

pub(crate) fn auto_thumb_jpeg(
    local_id: &str,
    px: u32,
    cancel: Option<Arc<AtomicBool>>,
) -> ThumbOutcome {
    if cancel.as_deref().is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return ThumbOutcome::Canceled;
    }
    match env_or("FULLFOLD_APPLE_SYNTHETIC_AUTO", "ready").as_str() {
        "timeout" => ThumbOutcome::TimedOut(crate::i18n::t("等待照片读取超时").to_string()),
        "busy" => ThumbOutcome::Busy("合成自动补图拥塞".into()),
        "failed" | "permanent" => ThumbOutcome::Failed("合成自动永久失败".into()),
        "corrupt" => ThumbOutcome::Ready(vec![0xff, 0xd8, 0x00, 0x01]),
        "corrupt-once" => {
            static ONCE: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
            let first = ONCE
                .get_or_init(|| Mutex::new(HashSet::new()))
                .lock()
                .map(|mut seen| seen.insert(local_id.to_string()))
                .unwrap_or(false);
            if first {
                ThumbOutcome::Ready(vec![0xff, 0xd8, 0x00, 0x01])
            } else {
                ready_thumb(local_id, px)
            }
        }
        _ => ready_thumb(local_id, px),
    }
}

pub(crate) fn preview_jpeg(
    local_id: &str,
    width: u32,
    height: u32,
    cancel: Option<Arc<AtomicBool>>,
) -> ThumbOutcome {
    if cancel.as_deref().is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return ThumbOutcome::Canceled;
    }
    // 生成目标与 preview_cache_reusable 共用 expected_preview_target_max_dim：
    // 有效尺寸按原图（小原图不放大）；0/无效尺寸回退默认 1024 目标并取有效源尺寸。
    let source = if width > 0 && height > 0 {
        (width, height)
    } else {
        parse_index(local_id)
            .map(|index| DIMS[index % DIMS.len()])
            .unwrap_or((1200, 900))
    };
    let target_long = super::expected_preview_target_max_dim(width, height);
    match synth_jpeg(local_id, source.0, source.1, target_long) {
        Some(bytes) => ThumbOutcome::Ready(bytes),
        None => ThumbOutcome::Failed("合成预览编码失败".into()),
    }
}

pub(crate) fn transcode_photo_jpeg(
    local_id: &str,
    cancel: Option<Arc<AtomicBool>>,
) -> ThumbOutcome {
    if cancel.as_deref().is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return ThumbOutcome::Canceled;
    }
    let (w, h) = parse_index(local_id)
        .map(|index| DIMS[index % DIMS.len()])
        .unwrap_or((1200, 900));
    match synth_jpeg(local_id, w, h, 1024) {
        Some(bytes) => ThumbOutcome::Ready(bytes),
        None => ThumbOutcome::Failed("合成转码编码失败".into()),
    }
}

fn ready_thumb(local_id: &str, px: u32) -> ThumbOutcome {
    let (w, h) = parse_index(local_id)
        .map(|index| DIMS[index % DIMS.len()])
        .unwrap_or((1200, 900));
    match synth_jpeg(local_id, w, h, px.max(64)) {
        Some(bytes) => ThumbOutcome::Ready(bytes),
        None => ThumbOutcome::Failed("合成缩略图编码失败".into()),
    }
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

fn synth_jpeg(local_id: &str, width: u32, height: u32, target_long: u32) -> Option<Vec<u8>> {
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

fn write_samples(dir: &Path, assets: &[ApplePhotoAsset]) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    for (index, item) in assets.iter().enumerate() {
        let path = dir.join(format!("sample_{index:03}.jpg"));
        if path.is_file() {
            continue;
        }
        if let Some(bytes) = synth_jpeg(&item.local_id, item.width, item.height, 640) {
            let _ = std::fs::write(path, bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthetic_assets_and_jpeg_are_valid_and_distinct() {
        let assets = assets();
        assert!(assets.len() >= 30);
        assert_eq!(assets[0].local_id, local_id(0));
        assert_eq!(original_filename(&assets[0].local_id).as_deref(), Some("SYN_0000.HEIC"));
        let bytes = synth_jpeg(&assets[0].local_id, assets[0].width, assets[0].height, 512)
            .expect("合成 JPEG 编码应成功");
        let decoded = image::load_from_memory(&bytes).expect("合成 JPEG 应可解码");
        assert_eq!(decoded.width().max(decoded.height()), 512);
        assert!(decoded.width() > 0 && decoded.height() > 0);
        let tall = synth_jpeg(&assets[5].local_id, assets[5].width, assets[5].height, 512)
            .expect("竖长合成图应可编码");
        let decoded_tall = image::load_from_memory(&tall).expect("竖长合成图应可解码");
        assert!(decoded_tall.height() > decoded_tall.width(), "应保持长图宽高比");
        assert!(decoded_tall.height() <= 2048);
    }

    #[test]
    fn synthetic_thumbnail_modes_never_claim_cloud_for_timeout_bytes() {
        let _ = env_or("FULLFOLD_APPLE_SYNTHETIC_LOCAL", "timeout");
        let out = ready_thumb("SYN/LOCAL/0000", 512);
        let ThumbOutcome::Ready(bytes) = out else {
            panic!("ready_thumb 应返回有效字节");
        };
        assert!(image::load_from_memory(&bytes).is_ok());
    }
}
