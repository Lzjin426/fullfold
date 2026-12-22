//! iCloud 照片只读外部源平台桥（PhotoKit）。
//!
//! 只读取元数据、缩略图、按需预览与原件；绝不写入、编辑或删除系统照片库。
//! 非 macOS 平台提供空桩，保证跨平台条件编译安全。

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use fullfold_core::apple_photos::{ApplePhotoAlbumsSnapshot, ApplePhotoAsset, PhotoPermission};

mod media_kind;
mod preview_cache;
pub(crate) use preview_cache::{
    expected_preview_max_dim, expected_preview_target_max_dim, jpeg_dimensions,
    preview_cache_reusable, reuse_or_discard_preview_cache,
};
pub(crate) use media_kind::{
    AnimatedOriginalAction, AnimatedOriginalKind, LivePhotoImportPlan, PHOTO_SUBTYPE_LIVE,
    PHOTO_SUBTYPE_SCREENSHOT, classify_animated_original, is_live_photo_subtypes,
    is_screenshot_subtypes, live_photo_import_plan, preserved_import_filename,
    sniff_animated_original,
};
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
mod macos_albums;
#[cfg(target_os = "macos")]
mod macos_live;
mod live_view;
#[cfg(target_os = "macos")]
mod macos_live_view;
#[cfg(target_os = "macos")]
mod macos_image;
#[cfg(feature = "devtools")]
mod synthetic;

pub(crate) use live_view::{AppleLiveLoadOutcome, AppleLivePhotoView, AppleLiveViewEvent};

/// 缩略图任务在云端占位时的错误哨兵（UI 据此显示云朵占位而不是失败图标）。
pub(crate) const CLOUD_ONLY_ERROR: &str = "ICLOUD_ONLY";
/// 任务被取消时的哨兵错误（代际已变，结果直接丢弃）。
pub(crate) const CANCELED_ERROR: &str = "CANCELED";
/// 全库枚举被取消时返回的错误文本。
pub(crate) const FETCH_CANCELED_ERROR: &str = "CANCELED";
/// 暂时性超时错误前缀：与永久失败区分，UI 可据此安排受控退避重试。
pub(crate) const TIMEOUT_ERROR_PREFIX: &str = "ICLOUD_TIMEOUT:";
/// 后台拥塞/暂时拒绝错误前缀：不代表照片本身永久失败。
pub(crate) const BUSY_ERROR_PREFIX: &str = "ICLOUD_BUSY:";

/// 缩略图任务错误分类：云端占位不是失败，超时/拥塞可恢复，其余为永久失败。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ThumbErrorKind {
    CloudOnly,
    Canceled,
    Timeout,
    Busy,
    InvalidData,
    Permanent,
}

pub(crate) fn encode_timeout_error(message: &str) -> String {
    format!("{TIMEOUT_ERROR_PREFIX}{message}")
}

pub(crate) fn encode_busy_error(message: &str) -> String {
    format!("{BUSY_ERROR_PREFIX}{message}")
}

pub(crate) fn classify_thumb_error(message: &str) -> ThumbErrorKind {
    if message == CLOUD_ONLY_ERROR {
        ThumbErrorKind::CloudOnly
    } else if message == CANCELED_ERROR {
        ThumbErrorKind::Canceled
    } else if message.starts_with(TIMEOUT_ERROR_PREFIX) {
        ThumbErrorKind::Timeout
    } else if message.starts_with(BUSY_ERROR_PREFIX) {
        ThumbErrorKind::Busy
    } else {
        ThumbErrorKind::Permanent
    }
}

/// 跨平台原子写入缓存文件（先写临时文件再 rename，避免旧图/半文件写回）。
pub(crate) fn write_cache_file(dest: &std::path::Path, bytes: &[u8]) -> std::result::Result<(), String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| {
            crate::i18n::tf("创建缓存目录失败：{}", &[("0", e.to_string())])
        })?;
    }
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let mut tmp = dest.as_os_str().to_os_string();
    tmp.push(format!(".{seq}.tmp"));
    let tmp = std::path::PathBuf::from(tmp);
    std::fs::write(&tmp, bytes).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        crate::i18n::tf("写入缓存失败：{}", &[("0", e.to_string())])
    })?;
    std::fs::rename(&tmp, dest).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        crate::i18n::tf("替换缓存失败：{}", &[("0", e.to_string())])
    })?;
    #[cfg(not(target_family = "wasm"))]
    fullfold_core::cache::trim_after_cache_write(dest, Some(dest));
    if !dest.is_file() {
        return Err(crate::i18n::t("缓存文件写入后丢失").to_string());
    }
    Ok(())
}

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

/// 自动/本地 Apple 缩略图缓存目标路径（跨平台纯计算，不触盘）。
pub(crate) fn thumb_cache_path(cache_root: &std::path::Path, local_id: &str, px: u32) -> std::path::PathBuf {
    let hash = id_hash_hex(local_id);
    cache_root
        .join("apple-photos")
        .join("thumbs")
        .join(format!("{hash}-{px}.jpg"))
}

/// Apple 高清预览缓存目标路径（`.fullfold/cache/apple-photos/previews/<hash>.jpg`，可删重建）。
pub(crate) fn preview_cache_path(cache_root: &std::path::Path, local_id: &str) -> std::path::PathBuf {
    let hash = id_hash_hex(local_id);
    cache_root
        .join("apple-photos")
        .join("previews")
        .join(format!("{hash}.jpg"))
}

/// 校验某路径是否正是该 localIdentifier 的规范预览缓存文件（跨平台纯逻辑，不触盘）。
///
/// 哈希写入文件名避免把 untrusted localIdentifier 续进路径，路径整体必须与统一公式一致，
/// 拒绝任意本地路径与 `..` 穿越写法。内容是否达到当前分辨率要求另由
/// [`preview_cache_reusable`] 校验，两者组合使用保证新旧预览逻辑一致。
pub(crate) fn is_preview_cache_path(
    cache_root: &std::path::Path,
    local_id: &str,
    path: &std::path::Path,
) -> bool {
    !local_id.is_empty()
        && !local_id.chars().any(|c| c.is_control())
        && path == preview_cache_path(cache_root, local_id)
}

/// 当前平台是否支持 iCloud 照片外部源。
pub(crate) const fn supported() -> bool {
    cfg!(target_os = "macos")
}

/// 随 App 失活同步推进，供窗口激活回调之前的绘制使用。
pub(crate) fn foreground_epoch() -> u64 {
    #[cfg(feature = "devtools")]
    if let Some(epoch) = synthetic::epoch() {
        return epoch;
    }
    #[cfg(target_os = "macos")]
    {
        macos::foreground_epoch()
    }
    #[cfg(not(target_os = "macos"))]
    {
        0
    }
}

/// Apple 展示与侧栏计数的前台会话号，仅在界面线程调用。
pub(crate) fn active_foreground_epoch() -> Option<u64> {
    #[cfg(feature = "devtools")]
    if let Some(epoch) = synthetic::epoch() {
        return Some(epoch);
    }
    #[cfg(target_os = "macos")]
    {
        macos::active_foreground_epoch()
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// 核对部分授权集合，仅比较同一查询中的总数与标识。
pub(crate) fn limited_scope_matches(ids: &[String]) -> Option<bool> {
    #[cfg(feature = "devtools")]
    if synthetic::active() {
        let _ = ids;
        return Some(true);
    }
    #[cfg(target_os = "macos")]
    {
        macos::limited_scope_matches(ids)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = ids;
        None
    }
}

#[cfg(all(fullfold_dev_edition, target_os = "macos"))]
/// 一次性 Dev 测试构建专用的手动开关；正常启动绝不触发任何检查。
pub(crate) const HEADLESS_COUNT_PROBE_SWITCH: &str = "--apple-photo-count-probe";

#[cfg(all(fullfold_dev_edition, target_os = "macos"))]
/// 只有参数列表中出现完全一致的专用开关时才进入无界面检查。
pub(crate) fn headless_probe_requested<I, S>(args: I) -> bool
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    args.into_iter()
        .any(|arg| arg.as_ref() == HEADLESS_COUNT_PROBE_SWITCH)
}

#[cfg(all(fullfold_dev_edition, target_os = "macos"))]
/// 把既有授权状态与“可见总数是否大于零”折叠为三种固定输出；
/// 未授权/受限/未决定时绝不调用计数闭包，也绝不把权限问题当作“无”。
pub(crate) fn headless_probe_classify(
    status: PhotoPermission,
    platform_supported: bool,
    positive: impl FnOnce() -> Option<bool>,
) -> &'static str {
    if !platform_supported || !status.can_read() {
        return "无法判断";
    }
    match positive() {
        Some(true) => "有",
        Some(false) => "无",
        None => "无法判断",
    }
}

#[cfg(all(fullfold_dev_edition, target_os = "macos"))]
/// 无界面“只看有无”检查：只调用官方授权状态查询与真实源查询条件下的
/// PHFetchResult.count 是否大于零，不请求授权、不枚举资产、不写配置、不建窗口。
pub(crate) fn headless_count_probe() -> &'static str {
    headless_probe_classify(authorization_status(), supported(), || {
        #[cfg(target_os = "macos")]
        {
            macos::probe_scope_count_positive()
        }
        #[cfg(not(target_os = "macos"))]
        {
            None
        }
    })
}

#[cfg(all(fullfold_dev_edition, target_os = "macos"))]
#[cfg(test)]
mod headless_probe_tests {
    use super::*;
    use fullfold_core::apple_photos::PhotoPermission::*;

    #[test]
    fn probe_switch_requires_exact_manual_flag() {
        assert!(!headless_probe_requested::<_, &str>([]));
        assert!(!headless_probe_requested(["--help"]));
        assert!(!headless_probe_requested(["--apple-photo-count-probe=1"]));
        assert!(headless_probe_requested(["--apple-photo-count-probe"]));
    }

    #[test]
    fn probe_maps_existing_permission_and_count_presence_only() {
        let no_query = || -> Option<bool> { panic!("未授权时不得调用计数查询") };
        assert_eq!(headless_probe_classify(Authorized, true, || Some(true)), "有");
        assert_eq!(headless_probe_classify(Limited, true, || Some(true)), "有");
        assert_eq!(headless_probe_classify(Authorized, true, || Some(false)), "无");
        assert_eq!(headless_probe_classify(Limited, true, || Some(false)), "无");
        assert_eq!(headless_probe_classify(NotDetermined, true, no_query), "无法判断");
        assert_eq!(headless_probe_classify(Denied, true, no_query), "无法判断");
        assert_eq!(headless_probe_classify(Restricted, true, no_query), "无法判断");
        assert_eq!(headless_probe_classify(Authorized, false, no_query), "无法判断");
        assert_eq!(headless_probe_classify(Authorized, true, || None), "无法判断");
    }
}

/// 读取当前照片库授权状态。
pub(crate) fn authorization_status() -> PhotoPermission {
    #[cfg(feature = "devtools")]
    if synthetic::active() {
        return synthetic::authorization_status();
    }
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
    #[cfg(feature = "devtools")]
    if synthetic::active() {
        synthetic::request_authorization(callback);
        return;
    }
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
    #[cfg(feature = "devtools")]
    if synthetic::active() {
        return synthetic::fetch_assets(cancel);
    }
    #[cfg(target_os = "macos")]
    {
        macos::fetch_assets(cancel)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = cancel;
        Err(crate::i18n::t("当前平台不支持 iCloud 照片").to_string())
    }
}

/// 可取消的用户相簿与「最近添加」智能相簿只读枚举：仅返回当前授权范围内含可见资产的相簿。
pub(crate) fn fetch_albums_cancellable(
    expected_limited_ids: Option<&[String]>,
    cancel: Option<&AtomicBool>,
) -> Result<ApplePhotoAlbumsSnapshot, String> {
    #[cfg(feature = "devtools")]
    if synthetic::active() {
        let _ = expected_limited_ids;
        return synthetic::fetch_albums(cancel);
    }
    #[cfg(target_os = "macos")]
    {
        macos_albums::fetch_albums(expected_limited_ids, cancel)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (expected_limited_ids, cancel);
        Err(crate::i18n::t("当前平台不支持 iCloud 照片").to_string())
    }
}

/// 授权状态允许时的轻量 O(1) 资产计数：只调用 `PHFetchResult.count`，绝不枚举 asset。
///
/// 未授权 / 平台不支持时直接返回 `None`，不弹窗、不扫描、不触发磁盘 IO。
pub(crate) fn asset_count_lightweight() -> Option<usize> {
    #[cfg(feature = "devtools")]
    if synthetic::active() {
        return asset_count_if_readable(synthetic::authorization_status(), true, || {
            Some(synthetic::asset_count())
        });
    }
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

/// 按需读取真实原件文件名（导入 / 导出时使用；网格枚举不逐张查询）。
pub(crate) fn original_filename(local_id: &str) -> Option<String> {
    #[cfg(feature = "devtools")]
    if synthetic::active() {
        return synthetic::original_filename(local_id);
    }
    #[cfg(target_os = "macos")]
    {
        macos::original_filename(local_id)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = local_id;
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
        #[cfg(feature = "devtools")]
    if synthetic::active() {
        return synthetic::thumbnail_jpeg(local_id, px, cancel);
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

/// 当前屏自动补图专用：联网拉取目标尺寸缩略图（允许 PhotoKit 访问 iCloud），
/// 不请求高清预览或原件。是否允许发起与结果的权限/当前屏校验由调用方负责。
pub(crate) fn auto_thumb_jpeg(
    local_id: &str,
    px: u32,
    cancel: Option<Arc<AtomicBool>>,
) -> ThumbOutcome {
    if is_canceled(cancel.as_deref()) {
        return ThumbOutcome::Canceled;
    }
        #[cfg(feature = "devtools")]
    if synthetic::active() {
        return synthetic::auto_thumb_jpeg(local_id, px, cancel);
    }
#[cfg(target_os = "macos")]
    {
        macos::auto_thumb_jpeg(local_id, px, cancel)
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
        #[cfg(feature = "devtools")]
    if synthetic::active() {
        return synthetic::preview_jpeg(local_id, width, height, cancel);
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
        #[cfg(feature = "devtools")]
    if synthetic::active() {
        return synthetic::transcode_photo_jpeg(local_id, cancel);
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
        #[cfg(feature = "devtools")]
    if synthetic::active() {
        return ThumbOutcome::CloudOnly;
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

/// 当前照片资产是否为 Live Photo（仅查询 `PHAssetMediaSubtypePhotoLive`，不取资源/不联网）。
pub(crate) fn is_live_photo(local_id: &str) -> bool {
    #[cfg(feature = "devtools")]
    if synthetic::active() {
        return synthetic::is_live_photo(local_id);
    }
    #[cfg(target_os = "macos")]
    {
        macos_live::is_live_photo(local_id)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = local_id;
        false
    }
}

/// 导出 Live Photo 伴生视频原件（`PHAssetResourceTypePairedVideo` /
/// `FullSizePairedVideo`，允许联网拉取 iCloud）。
///
/// 调用方在 `is_live_photo` 为真后按 `live_photo_import_plan` 的电影文件名写入；
/// 照片本体仍走 `export_original`。非 macOS / devtools 合成源安全返回 `CloudOnly`。
pub(crate) fn export_live_photo_video(
    local_id: &str,
    dest: &std::path::Path,
    cancel: Option<Arc<AtomicBool>>,
) -> ThumbOutcome {
    if is_canceled(cancel.as_deref()) {
        return ThumbOutcome::Canceled;
    }
    #[cfg(feature = "devtools")]
    if synthetic::active() {
        let _ = (local_id, dest, cancel);
        return ThumbOutcome::CloudOnly;
    }
    #[cfg(target_os = "macos")]
    {
        macos_live::export_live_photo_video(local_id, dest, cancel)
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

/// PhotoKit 图片回调 info 中与结果判定相关的字段（已从 NSDictionary 解出）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ImageResultMeta {
    pub is_degraded: bool,
    pub is_cancelled: bool,
    pub is_in_cloud: bool,
    pub error: Option<(String, i64, String)>,
}

/// PhotoKit 图片回调的下一步处理。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ImageCallbackDecision {
    /// 降质中间结果：继续等待最终回调，不提前返回也不判失败。
    WaitDegraded,
    /// 已拿到最终可编码图像。
    EncodeImage,
    Canceled,
    CloudOnly,
    Failed(String),
}

/// 判定 PhotoKit 图片回调：只有系统明确报告云端/联网错误时才判云端；
/// 取消、空图、临时错误与超时绝不冒充云端。
pub(crate) fn classify_image_result(
    image_present: bool,
    meta: &ImageResultMeta,
) -> ImageCallbackDecision {
    if meta.is_cancelled {
        return ImageCallbackDecision::Canceled;
    }
    if let Some((domain, code, detail)) = &meta.error {
        // PHPhotosErrorUserCancelled = 3072
        if domain == "PHPhotosErrorDomain" && *code == 3072 {
            return ImageCallbackDecision::Canceled;
        }
        if !image_present {
            if export_error_is_cloud(domain, *code) || meta.is_in_cloud {
                return ImageCallbackDecision::CloudOnly;
            }
            let detail = detail.trim();
            let message = if detail.is_empty() {
                format!("{domain} ({code})")
            } else {
                detail.to_string()
            };
            return ImageCallbackDecision::Failed(crate::i18n::tf(
                "照片读取失败：{message}",
                &[("message", message)],
            ));
        }
    }
    if image_present {
        return if meta.is_degraded {
            ImageCallbackDecision::WaitDegraded
        } else {
            ImageCallbackDecision::EncodeImage
        };
    }
    if meta.is_in_cloud {
        return ImageCallbackDecision::CloudOnly;
    }
    if meta.is_degraded {
        return ImageCallbackDecision::WaitDegraded;
    }
    ImageCallbackDecision::Failed(crate::i18n::t("无法读取照片图像").to_string())
}

/// 图片读取超时的固定结果：可恢复的超时，不冒充云端，允许受控重试。
pub(crate) fn photo_read_timeout_outcome() -> ThumbOutcome {
    ThumbOutcome::TimedOut(crate::i18n::t("等待照片读取超时").to_string())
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
    /// 本地/网络等待超时（可恢复，独立于云端与永久失败）。
    TimedOut(String),
    /// 暂时拥塞 / 后台队列满（可恢复）。
    Busy(String),
    /// 其它永久失败。
    Failed(String),
}

#[cfg(test)]
#[path = "../../../tests/unit/apple_photos_platform_tests.rs"]
mod platform_tests;
