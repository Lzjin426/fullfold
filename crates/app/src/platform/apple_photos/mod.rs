//! Apple / iCloud 照片只读外部源平台桥（PhotoKit）。
//!
//! 只读取元数据、缩略图、按需预览与原件；绝不写入、编辑或删除系统照片库。
//! 非 macOS 平台提供空桩，保证跨平台条件编译安全。

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use fullfold_core::apple_photos::{ApplePhotoAsset, PhotoPermission};

#[cfg(target_os = "macos")]
mod macos;

/// 缩略图任务在云端占位时的错误哨兵（UI 据此显示云朵占位而不是失败图标）。
pub(crate) const CLOUD_ONLY_ERROR: &str = "ICLOUD_ONLY";
/// 任务被取消时的哨兵错误（代际已变，结果直接丢弃）。
pub(crate) const CANCELED_ERROR: &str = "CANCELED";
/// 全库枚举被取消时返回的错误文本。
pub(crate) const FETCH_CANCELED_ERROR: &str = "CANCELED";

/// 从 `QuietImage::thumb_source` 的合成路径还原 Apple 照片 localIdentifier。
pub(crate) fn source_local_id(path: &std::path::Path) -> Option<String> {
    let text = path.to_string_lossy();
    text.strip_prefix(fullfold_core::quiet_gallery::APPLE_PHOTO_SOURCE_PREFIX)
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty())
}

/// 从合成源路径提取 localIdentifier 的短哈希标签（缓存文件名用）。
pub(crate) fn id_hash_hex(local_id: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(local_id.as_bytes());
    let mut out = String::with_capacity(32);
    for byte in digest.iter().take(16) {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// 当前平台是否支持 Apple / iCloud 照片外部源。
pub(crate) const fn supported() -> bool {
    cfg!(target_os = "macos")
}

/// 读取当前照片库授权状态。
pub(crate) fn authorization_status() -> PhotoPermission {
    #[cfg(target_os = "macos")]
    {
        macos::authorization_status()
    }
    #[cfg(not(target_os = "macos"))]
    {
        PhotoPermission::NotDetermined
    }
}

/// 请求照片库只读访问授权；回调最终授权状态（在后台线程调用）。
pub(crate) fn request_authorization(callback: impl FnOnce(PhotoPermission) + Send + 'static) {
    #[cfg(target_os = "macos")]
    {
        macos::request_authorization(callback);
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = callback;
    }
}

/// 拉取全部照片与视频条目（只读元数据），按创建时间倒序。
pub(crate) fn fetch_assets() -> Result<Vec<ApplePhotoAsset>, String> {
    fetch_assets_cancellable(None)
}

/// 可取消的全库元数据枚举：取消时尽快返回 `FETCH_CANCELED_ERROR`。
pub(crate) fn fetch_assets_cancellable(
    cancel: Option<&AtomicBool>,
) -> Result<Vec<ApplePhotoAsset>, String> {
    #[cfg(target_os = "macos")]
    {
        macos::fetch_assets(cancel)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = cancel;
        Err(crate::i18n::t("当前平台不支持 Apple 照片").to_string())
    }
}

/// 授权状态允许时的轻量 O(1) 资产计数：只调用 `PHFetchResult.count`，绝不枚举 asset。
///
/// 未授权 / 平台不支持时直接返回 `None`，不弹窗、不扫描、不触发磁盘 IO。
pub(crate) fn asset_count_lightweight() -> Option<usize> {
    asset_count_if_readable(authorization_status(), supported(), || {
        #[cfg(target_os = "macos")]
        {
            macos::fetch_asset_count()
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    })
}

/// 轻量计数决策（纯函数，供回归测试验证未授权路径绝不调用枚举/计数闭包）。
pub(crate) fn asset_count_if_readable(
    status: PhotoPermission,
    platform_supported: bool,
    count: impl FnOnce() -> Option<usize>,
) -> Option<usize> {
    if platform_supported && status.can_read() {
        count()
    } else {
        None
    }
}

/// 请求本地缩略图（不联网）；云端占位返回 `ThumbOutcome::CloudOnly`。
pub(crate) fn thumbnail_jpeg(
    local_id: &str,
    px: u32,
    cancel: Option<Arc<AtomicBool>>,
) -> ThumbOutcome {
    if is_canceled(cancel.as_deref()) {
        return ThumbOutcome::Canceled;
    }
    #[cfg(target_os = "macos")]
    {
        macos::thumbnail_jpeg(local_id, px, cancel)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (local_id, px, cancel);
        ThumbOutcome::CloudOnly
    }
}

/// 请求高清预览（允许联网拉取 iCloud 原件）；离线/云端不可得返回 `CloudOnly`。
pub(crate) fn preview_jpeg(
    local_id: &str,
    width: u32,
    height: u32,
    cancel: Option<Arc<AtomicBool>>,
) -> ThumbOutcome {
    if is_canceled(cancel.as_deref()) {
        return ThumbOutcome::Canceled;
    }
    #[cfg(target_os = "macos")]
    {
        macos::preview_jpeg(local_id, width, height, cancel)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (local_id, width, height, cancel);
        ThumbOutcome::CloudOnly
    }
}

/// 把 HEIC/HEIF/AVIF 等暂不支持直存的照片按最大像素分辨率转成 JPEG 字节。
pub(crate) fn transcode_photo_jpeg(
    local_id: &str,
    cancel: Option<Arc<AtomicBool>>,
) -> ThumbOutcome {
    if is_canceled(cancel.as_deref()) {
        return ThumbOutcome::Canceled;
    }
    #[cfg(target_os = "macos")]
    {
        macos::transcode_photo_jpeg(local_id, cancel)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (local_id, cancel);
        ThumbOutcome::CloudOnly
    }
}

/// 把视频/照片原件按需下载到指定文件（允许联网）；返回是否成功写入。
pub(crate) fn export_original(
    local_id: &str,
    dest: &std::path::Path,
    cancel: Option<Arc<AtomicBool>>,
) -> ThumbOutcome {
    if is_canceled(cancel.as_deref()) {
        return ThumbOutcome::Canceled;
    }
    #[cfg(target_os = "macos")]
    {
        macos::export_original(local_id, dest, cancel)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (local_id, dest, cancel);
        ThumbOutcome::CloudOnly
    }
}

fn is_canceled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
}

/// 判断 PhotoKit 原件导出回调的 NSError 是否属于真实云端/网络不可用。
///
/// 只有网络/云端域（或 PhotoKit 明确要求联网/网络失败码）才映射为 `CloudOnly`；
/// 本地磁盘写入、空间不足、资源非法等错误必须返回 `Failed`，避免误导用户重试网络。
pub(crate) fn export_error_is_cloud(domain: &str, code: i64) -> bool {
    match domain {
        "NSURLErrorDomain" | "CloudPhotoLibraryErrorDomain" => true,
        // PHPhotosErrorNetworkAccessRequired(3164) / PHPhotosErrorNetworkError(3169)
        "PHPhotosErrorDomain" => matches!(code, 3164 | 3169),
        _ => false,
    }
}

/// 把传入 `ImportSource::Bytes` 的文件名对齐到实际字节格式，保证扩展名与魔数一致。
///
/// 例如 `.HEIC` 文件名配转码后的 JPEG 字节 → 返回 `stem.jpg`。无法识别为 core 可直接
/// 导入的图片格式（JPEG/PNG/GIF/WebP/BMP/TIFF/ICO）时返回 `None`。
pub(crate) fn align_import_filename_with_bytes(filename: &str, bytes: &[u8]) -> Option<String> {
    let format = image::guess_format(bytes).ok()?;
    let actual_ext = match format {
        image::ImageFormat::Jpeg => "jpg",
        image::ImageFormat::Png => "png",
        image::ImageFormat::Gif => "gif",
        image::ImageFormat::WebP => "webp",
        image::ImageFormat::Bmp => "bmp",
        image::ImageFormat::Tiff => "tiff",
        image::ImageFormat::Ico => "ico",
        _ => return None,
    };
    let trimmed = filename.trim();
    let fallback = if trimmed.is_empty() {
        crate::i18n::t("照片")
    } else {
        trimmed
    };
    let (stem, current_ext) = match fallback.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !stem.ends_with('/') && !stem.ends_with('\\') => {
            (stem, Some(ext.to_ascii_lowercase()))
        }
        _ => (fallback, None),
    };
    let compatible = match actual_ext {
        "jpg" => matches!(current_ext.as_deref(), Some("jpg" | "jpeg")),
        "tiff" => matches!(current_ext.as_deref(), Some("tif" | "tiff")),
        other => current_ext.as_deref() == Some(other),
    };
    if compatible {
        Some(fallback.to_string())
    } else {
        Some(format!("{stem}.{actual_ext}"))
    }
}

/// 缩略图 / 预览 / 原件拉取结果。
#[derive(Debug, Clone)]
pub(crate) enum ThumbOutcome {
    /// 成功拿到本地字节。
    Ready(Vec<u8>),
    /// 原件只在 iCloud 云端（优化储存），当前未联网或未下载。
    CloudOnly,
    /// 任务已被取消（代际过期）。
    Canceled,
    /// 其它失败。
    Failed(String),
}
