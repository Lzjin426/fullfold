//! Apple / iCloud 照片只读外部源平台桥（PhotoKit）。
//!
//! 只读取元数据、缩略图、按需预览与原件；绝不写入、编辑或删除系统照片库。
//! 非 macOS 平台提供空桩，保证跨平台条件编译安全。

use fullfold_core::apple_photos::{ApplePhotoAsset, PhotoPermission};

#[cfg(target_os = "macos")]
mod macos;

/// 缩略图任务在云端占位时的错误哨兵（UI 据此显示云朵占位而不是失败图标）。
pub(crate) const CLOUD_ONLY_ERROR: &str = "ICLOUD_ONLY";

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
    #[cfg(target_os = "macos")]
    {
        macos::fetch_assets()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("当前平台不支持 Apple 照片".to_string())
    }
}

/// 请求本地缩略图（不联网）；云端占位返回 `ThumbOutcome::CloudOnly`。
pub(crate) fn thumbnail_jpeg(local_id: &str, px: u32) -> ThumbOutcome {
    #[cfg(target_os = "macos")]
    {
        macos::thumbnail_jpeg(local_id, px)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (local_id, px);
        ThumbOutcome::CloudOnly
    }
}

/// 请求高清预览（允许联网拉取 iCloud 原件）；离线/云端不可得返回 `CloudOnly`。
pub(crate) fn preview_jpeg(local_id: &str, width: u32, height: u32) -> ThumbOutcome {
    #[cfg(target_os = "macos")]
    {
        macos::preview_jpeg(local_id, width, height)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (local_id, width, height);
        ThumbOutcome::CloudOnly
    }
}

/// 把视频/照片原件按需下载到指定文件（允许联网）；返回是否成功写入。
pub(crate) fn export_original(local_id: &str, dest: &std::path::Path) -> ThumbOutcome {
    #[cfg(target_os = "macos")]
    {
        macos::export_original(local_id, dest)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (local_id, dest);
        ThumbOutcome::CloudOnly
    }
}

/// 缩略图 / 预览 / 原件拉取结果。
#[derive(Debug, Clone)]
pub(crate) enum ThumbOutcome {
    /// 成功拿到本地字节。
    Ready(Vec<u8>),
    /// 原件只在 iCloud 云端（优化储存），当前未联网或未下载。
    CloudOnly,
    /// 其它失败。
    Failed(String),
}
