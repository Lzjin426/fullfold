//! 缩略图缓存：长边 512、JPEG 80，键含 sha256 与源文件 mtime。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, ImageEncoder};

use crate::api::{CoreError, Result};
use crate::meta;
use crate::util::atomic_write;

const JPEG_QUALITY: u8 = 80;

/// 允许的三档缩略图尺寸；其它值就近取整。
pub(crate) fn normalize_px(px: u32) -> u32 {
    const SIZES: [u32; 3] = [256, 512, 1024];
    SIZES
        .into_iter()
        .min_by_key(|size| size.abs_diff(px))
        .unwrap_or(512)
}

/// 缓存路径：`<meta_dir>/cache/thumbs/<sha256>-<mtime>-<px>.jpg`。
pub(crate) fn cache_path(root: &Path, sha256: &str, mtime: i64, px: u32) -> PathBuf {
    crate::util::meta_dir(root)
        .join("cache")
        .join("thumbs")
        .join(format!("{sha256}-{mtime}-{}.jpg", normalize_px(px)))
}

/// 同步生成缩略图；同一路径并发调用串行化。
pub(crate) fn ensure(
    root: &Path,
    original: &Path,
    sha256: &str,
    mtime: i64,
    px: u32,
) -> Result<PathBuf> {
    let path = cache_path(root, sha256, mtime, px);
    if path.is_file() {
        return Ok(path);
    }

    let lock = lock_for(&path);
    let _guard = lock
        .lock()
        .map_err(|_| CoreError::Locked("缩略图锁被污染".to_string()))?;
    if path.is_file() {
        return Ok(path);
    }

    let image = image::open(original)
        .map_err(|e| CoreError::Corrupt(format!("无法解码 {}：{e}", original.display())))?;
    let orientation = meta::orientation(original);
    let image = meta::apply_orientation(image, orientation);
    let target = normalize_px(px);
    let thumbnail = if image.width().max(image.height()) > target {
        image.thumbnail(target, target)
    } else {
        image
    }
    .to_rgb8();

    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, JPEG_QUALITY)
        .write_image(
            thumbnail.as_raw(),
            thumbnail.width(),
            thumbnail.height(),
            ExtendedColorType::Rgb8,
        )
        .map_err(|e| CoreError::Unsupported(format!("JPEG 编码失败：{e}")))?;
    atomic_write(&path, &bytes)?;
    Ok(path)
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
