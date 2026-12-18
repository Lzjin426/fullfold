//! iCloud 照片缩略图任务：已有本地小图直接复用；缺图且成功预览已落盘时
//! 在工作线程从同一份预览派生真实小尺寸 JPEG（不联网、不把高清文件当小图缓存）。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, ImageEncoder};

const THUMB_QUALITY: u8 = 85;

pub(crate) fn preview_path(cache_root: &Path, local_id: &str) -> PathBuf {
    let hash = crate::platform::apple_photos::id_hash_hex(local_id);
    cache_root
        .join("apple-photos")
        .join("previews")
        .join(format!("{hash}.jpg"))
}

pub(crate) fn thumb_path(cache_root: &Path, local_id: &str, px: u32) -> PathBuf {
    crate::platform::apple_photos::thumb_cache_path(cache_root, local_id, px)
}

/// 从预览 JPEG 字节派生真实小尺寸缩略图（长边不超过 `px`，保持宽高比）。
pub(crate) fn derive_small_thumb_jpeg(preview_bytes: &[u8], px: u32) -> Option<Vec<u8>> {
    let image = image::load_from_memory(preview_bytes).ok()?;
    let target = px.max(16);
    let thumb = if image.width().max(image.height()) > target {
        image.thumbnail(target, target)
    } else {
        image
    }
    .to_rgb8();
    let mut bytes = Vec::new();
    JpegEncoder::new_with_quality(&mut bytes, THUMB_QUALITY)
        .write_image(
            thumb.as_raw(),
            thumb.width(),
            thumb.height(),
            ExtendedColorType::Rgb8,
        )
        .ok()?;
    Some(bytes)
}

fn canceled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

/// Apple 缩略图结果：保持已有本地小图；有成功预览时后台派生小图；否则沿用原 PhotoKit 本地缩略图。
pub(crate) fn apple_thumb_result(
    local_id: &str,
    px: u32,
    cache_root: &Path,
    cancel: Option<Arc<AtomicBool>>,
) -> std::result::Result<PathBuf, String> {
    let dest = thumb_path(cache_root, local_id, px);
    if dest.is_file() {
        return Ok(dest);
    }
    if canceled(cancel.as_deref()) {
        return Err(crate::platform::apple_photos::CANCELED_ERROR.to_string());
    }
    let preview = preview_path(cache_root, local_id);
    if preview.is_file() {
        let bytes = std::fs::read(&preview)
            .map_err(|_| crate::i18n::t("无法生成照片缩略图").to_string())?;
        if canceled(cancel.as_deref()) {
            return Err(crate::platform::apple_photos::CANCELED_ERROR.to_string());
        }
        let derived = derive_small_thumb_jpeg(&bytes, px)
            .ok_or_else(|| crate::i18n::t("无法生成照片缩略图").to_string())?;
        if canceled(cancel.as_deref()) {
            return Err(crate::platform::apple_photos::CANCELED_ERROR.to_string());
        }
        if canceled(cancel.as_deref()) {
            return Err(crate::platform::apple_photos::CANCELED_ERROR.to_string());
        }
        return super::apple_ops::write_cache_file(&dest, &derived).map(|_| dest);
    }
    use crate::platform::apple_photos::ThumbOutcome;
    match crate::platform::apple_photos::thumbnail_jpeg(local_id, px, cancel.clone()) {
        ThumbOutcome::Ready(bytes) => {
            if canceled(cancel.as_deref()) {
                return Err(crate::platform::apple_photos::CANCELED_ERROR.to_string());
            }
            super::apple_ops::write_cache_file(&dest, &bytes).map(|_| dest)
        }
        ThumbOutcome::CloudOnly => {
            Err(crate::platform::apple_photos::CLOUD_ONLY_ERROR.to_string())
        }
        ThumbOutcome::Canceled => {
            Err(crate::platform::apple_photos::CANCELED_ERROR.to_string())
        }
        ThumbOutcome::TimedOut(message) => {
            Err(crate::platform::apple_photos::encode_timeout_error(&message))
        }
        ThumbOutcome::Busy(message) => {
            Err(crate::platform::apple_photos::encode_busy_error(&message))
        }
        ThumbOutcome::Failed(message) => Err(message),
    }
}

/// 后台执行当前屏自动补图任务：只联网取目标尺寸缩略图字节，取消后不回报；
/// 后台绝不直接写最终缓存文件，交由 UI 复核代次/权限/当前屏/手动优先后再落盘。
pub(crate) fn run_auto_thumb_job(
    tx: &super::MsgSink,
    local_id: String,
    px: u32,
    generation: u64,
    cancel: Arc<AtomicBool>,
) {
    use super::AppleFetchOutcome;
    use crate::platform::apple_photos::ThumbOutcome;
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    let outcome =
        crate::platform::apple_photos::auto_thumb_jpeg(&local_id, px, Some(cancel.clone()));
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    let result = match outcome {
        ThumbOutcome::Ready(bytes) => AppleFetchOutcome::ReadyBytes(bytes),
        ThumbOutcome::CloudOnly => AppleFetchOutcome::CloudOnly,
        ThumbOutcome::TimedOut(message) => AppleFetchOutcome::TimedOut(message),
        ThumbOutcome::Busy(message) => AppleFetchOutcome::Busy(message),
        ThumbOutcome::Failed(message) => AppleFetchOutcome::Failed(message),
        ThumbOutcome::Canceled => AppleFetchOutcome::Canceled,
    };
    let _ = tx.send(super::Msg::ApplePhotosAutoThumb {
        local_id,
        px,
        generation,
        result,
    });
}
