//! macOS PhotoKit 只读桥：授权状态/请求、资产元数据、缩略图、高清预览与原件导出。

use std::ffi::{CStr, c_char, c_void};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use block2::RcBlock;
use fullfold_core::apple_photos::{ApplePhotoAsset, PhotoPermission};
use objc::runtime::{BOOL, Object, YES, NO};
use objc::{class, msg_send, sel, sel_impl};
use objc2_app_kit::NSImage;
use objc2_foundation::{NSData, NSDictionary, NSError, NSString, NSURL};

use super::macos_image::{encode_photo_image, parse_image_result_meta};
use super::{export_error_is_cloud, FETCH_CANCELED_ERROR, ThumbOutcome};

pub(super) fn foreground_epoch() -> u64 {
    use std::sync::Once;
    use std::sync::atomic::AtomicU64;

    static EPOCH: AtomicU64 = AtomicU64::new(0);
    static OBSERVE: Once = Once::new();
    OBSERVE.call_once(|| {
        objc::rc::autoreleasepool(|| unsafe {
            let center: *mut Object = msg_send![class!(NSNotificationCenter), defaultCenter];
            let name = NSString::from_str("NSApplicationWillResignActiveNotification");
            let name = &*name as *const NSString as *mut Object;
            let handler = RcBlock::new(|_: *mut c_void| {
                EPOCH.fetch_add(1, Ordering::SeqCst);
            });
            let block = RcBlock::as_ptr(&handler) as *mut Object;
            let nil = std::ptr::null_mut::<Object>();
            // 进程级监听只持有静态计数，无窗口引用。nil 队列在通知发送线程同步执行。
            let _: *mut Object = msg_send![center, addObserverForName: name object: nil queue: nil usingBlock: block];
        });
    });
    EPOCH.load(Ordering::SeqCst)
}

/// 在界面线程确认是否属于一个仍有效的前台会话。
pub(super) fn active_foreground_epoch() -> Option<u64> {
    let epoch = foreground_epoch();
    objc::rc::autoreleasepool(|| unsafe {
        let app: *mut Object = msg_send![class!(NSApplication), sharedApplication];
        let active: BOOL = msg_send![app, isActive];
        (active == YES).then_some(epoch)
    })
}

pub(super) fn limited_scope_matches(ids: &[String]) -> Option<bool> {
    objc::rc::autoreleasepool(|| unsafe {
        let options = photo_fetch_options();
        let result: *mut Object = msg_send![class!(PHAsset), fetchAssetsWithOptions: options.0];
        if result.is_null() {
            return None;
        }
        let count: usize = msg_send![result, count];
        if count == 0 && library_unavailable() {
            return None;
        }
        if count != ids.len() {
            return Some(false);
        }

        // 一次查询内的数量和 localIdentifier 同属一份清单。
        let mut remaining: std::collections::HashSet<&str> = ids.iter().map(String::as_str).collect();
        for index in 0..count {
            let local_id = objc::rc::autoreleasepool(|| {
                let asset: *mut Object = msg_send![result, objectAtIndex: index];
                if asset.is_null() {
                    return None;
                }
                let id = nsstring_to_string(msg_send![asset, localIdentifier]);
                (!id.is_empty()).then_some(id)
            })?;
            if !remaining.remove(local_id.as_str()) {
                return Some(false);
            }
        }
        Some(remaining.is_empty())
    })
}

pub(super) fn brand_image(is_dark: bool) -> Option<Arc<gpui_kit::RenderImage>> {
    use gpui_kit::RenderImage;
    use std::sync::OnceLock;

    static GLYPH: OnceLock<Option<image::RgbaImage>> = OnceLock::new();
    static ON_LIGHT: OnceLock<Option<Arc<RenderImage>>> = OnceLock::new();
    static ON_DARK: OnceLock<Option<Arc<RenderImage>>> = OnceLock::new();
    let cache = if is_dark { &ON_DARK } else { &ON_LIGHT };
    cache.get_or_init(|| {
        let mut pixels = GLYPH.get_or_init(brand_glyph).as_ref()?.clone();
        let tone = if is_dark { 255 } else { 0 };
        for pixel in pixels.pixels_mut() {
            let alpha = pixel[3];
            let channel = if alpha == 0 { 0 } else { tone };
            *pixel = image::Rgba([channel, channel, channel, alpha]);
        }
        Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
    }).clone()
}

fn brand_glyph() -> Option<image::RgbaImage> {
    const BITMAP_PNG: usize = 4; // NSBitmapImageFileTypePNG
    objc::rc::autoreleasepool(|| {
        let name = NSString::from_str("apple.logo");
        let symbol = NSImage::imageWithSystemSymbolName_accessibilityDescription(&name, None)?;
        // CGImage 会按目标矩形拉伸符号。放大系统原始尺寸，保留长宽比与边距。
        unsafe {
            use objc2_core_foundation::{CGPoint, CGRect, CGSize};
            let source = symbol.size();
            let raster_scale = 4.;
            let mut bounds = CGRect::new(
                CGPoint::new(0., 0.),
                CGSize::new(source.width * raster_scale, source.height * raster_scale),
            );
            let cg_image =
                symbol.CGImageForProposedRect_context_hints(&mut bounds, None, None)?;
            let image_ptr = &*cg_image as *const objc2_core_graphics::CGImage;
            let rep: *mut Object = msg_send![class!(NSBitmapImageRep), alloc];
            let bitmap = RetainedObject(msg_send![rep, initWithCGImage: image_ptr]);
            let properties: *mut Object = msg_send![class!(NSDictionary), dictionary];
            let data: *mut Object =
                msg_send![bitmap.0, representationUsingType: BITMAP_PNG properties: properties];
            let data = data.cast::<NSData>().as_ref()?;
            image::load_from_memory_with_format(&data.to_vec(), image::ImageFormat::Png)
                .ok()
                .map(|image| image.to_rgba8())
        }
    })
}

#[link(name = "Photos", kind = "framework")]
unsafe extern "C" {}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGSize {
    width: f64,
    height: f64,
}

unsafe impl objc::Encode for CGSize {
    fn encode() -> objc::Encoding {
        // SAFETY: CGSize 在 64 位 macOS 上的 Objective-C 编码固定为两个 double。
        unsafe { objc::Encoding::from_str("{CGSize=dd}") }
    }
}

/// PHAuthorizationStatus / PHAccessLevel ReadWrite（读取相册需要读权限级别）。
const ACCESS_LEVEL_READ_WRITE: i64 = 2;
const ASSET_SOURCE_USER_LIBRARY: usize = 1 << 0;
const ASSET_SOURCE_CLOUD_SHARED: usize = 1 << 1;
const IMAGE_CONTENT_MODE_ASPECT_FIT: i64 = 0;
const DELIVERY_HIGH_QUALITY: i64 = 1;
const RESIZE_FAST: i64 = 1;
const RESIZE_EXACT: i64 = 2;

/// 主资源类型：优先完整尺寸（编辑后）照片/视频，其次原始 Photo/Video；绝不盲取 firstObject
/// （Live Photo 的伴生视频、AdjustmentData 等都不是主资源）。
const RESOURCE_TYPE_VIDEO: isize = 2;
const RESOURCE_TYPE_FULL_SIZE_PHOTO: isize = 5;
const RESOURCE_TYPE_FULL_SIZE_VIDEO: isize = 6;
const RESOURCE_TYPE_PHOTO: isize = 1;

/// 在 autoreleasepool drain 之前显式 `retain`，把裸指针以确定所有权带出池外，离开作用域自动 release。
struct RetainedObject(*mut Object);

impl Drop for RetainedObject {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                let _: () = msg_send![self.0, release];
            }
        }
    }
}

pub(super) fn authorization_status() -> PhotoPermission {
    objc::rc::autoreleasepool(|| unsafe {
        let raw: i64 = msg_send![class!(PHPhotoLibrary), authorizationStatusForAccessLevel: ACCESS_LEVEL_READ_WRITE];
        PhotoPermission::from_raw(raw)
    })
}

pub(super) fn request_authorization(callback: impl FnOnce(PhotoPermission) + Send + 'static) {
    let callback = std::sync::Mutex::new(Some(callback));
    // handler 参数是 PHAuthorizationStatus（NSInteger），不是 BOOL。
    let block = RcBlock::new(move |raw_status: isize| {
        let resolved = PhotoPermission::from_raw(raw_status as i64);
        let resolved = if resolved == PhotoPermission::NotDetermined {
            authorization_status()
        } else {
            resolved
        };
        if let Ok(mut slot) = callback.lock() {
            if let Some(cb) = slot.take() {
                cb(resolved);
            }
        }
    });
    unsafe {
        let ptr = RcBlock::as_ptr(&block) as *mut Object;
        let _: () = msg_send![class!(PHPhotoLibrary), requestAuthorizationForAccessLevel: ACCESS_LEVEL_READ_WRITE handler: ptr];
    }
}

pub(super) unsafe fn nsstring_to_string(ptr: *mut Object) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let raw: *const c_char = unsafe { msg_send![ptr, UTF8String] };
    if raw.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(raw).to_string_lossy().into_owned() }
    }
}

unsafe fn asset_from_id(local_id: &str) -> *mut Object {
    let id = NSString::from_str(local_id);
    let id_obj = &*id as *const NSString as *mut Object;
    let array: *mut Object = unsafe {
        msg_send![class!(NSArray), arrayWithObject: id_obj]
    };
    if array.is_null() {
        return std::ptr::null_mut();
    }
    let options = photo_fetch_options();
    let result: *mut Object = unsafe {
        msg_send![class!(PHAsset), fetchAssetsWithLocalIdentifiers: array options: options.0]
    };
    if result.is_null() {
        return std::ptr::null_mut();
    }
    let count: usize = unsafe { msg_send![result, count] };
    if count == 0 {
        return std::ptr::null_mut();
    }
    unsafe { msg_send![result, objectAtIndex: 0usize] }
}

/// 默认全库查询只含个人图库，需显式纳入照片 App 可访问的 iCloud 共享相簿。
fn photo_fetch_options() -> RetainedObject {
    unsafe {
        let options: *mut Object = msg_send![class!(PHFetchOptions), new];
        let _: () = msg_send![options, setIncludeAssetSourceTypes:
            ASSET_SOURCE_USER_LIBRARY | ASSET_SOURCE_CLOUD_SHARED];
        RetainedObject(options)
    }
}

fn library_unavailable() -> bool {
    unsafe {
        let library: *mut Object = msg_send![class!(PHPhotoLibrary), sharedPhotoLibrary];
        let error: *mut Object = msg_send![library, unavailabilityReason];
        if let Some(error) = error.cast::<NSError>().as_ref() {
            crate::logging::line(
                "WARN",
                &format!("PhotoKit library unavailable ({}, {})", error.domain(), error.code()),
            );
        }
        library.is_null() || !error.is_null()
    }
}

unsafe fn resource_type(resource: *mut Object) -> isize {
    unsafe { msg_send![resource, type] }
}

/// 从 PHAssetResource 列表中筛选主照片（FullSizePhoto > Photo）或主视频（FullSizeVideo > Video）。
unsafe fn main_resource(resources: *mut Object, is_video: bool) -> *mut Object {
    if resources.is_null() {
        return std::ptr::null_mut();
    }
    let count: usize = unsafe { msg_send![resources, count] };
    if count == 0 {
        return std::ptr::null_mut();
    }
    let wanted: &[isize] = if is_video {
        &[RESOURCE_TYPE_FULL_SIZE_VIDEO, RESOURCE_TYPE_VIDEO]
    } else {
        &[RESOURCE_TYPE_FULL_SIZE_PHOTO, RESOURCE_TYPE_PHOTO]
    };
    for &kind in wanted {
        for index in 0..count {
            let resource: *mut Object = unsafe { msg_send![resources, objectAtIndex: index] };
            if !resource.is_null() && unsafe { resource_type(resource) } == kind {
                return resource;
            }
        }
    }
    std::ptr::null_mut()
}

fn asset_is_video(asset: *mut Object) -> bool {
    let media_type: i64 = unsafe { msg_send![asset, mediaType] };
    media_type == 2
}

pub(super) fn fetch_assets(cancel: Option<&AtomicBool>) -> Result<Vec<ApplePhotoAsset>, String> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        return Err(FETCH_CANCELED_ERROR.to_string());
    }
    let status = authorization_status();
    if status == PhotoPermission::NotDetermined || status.is_blocked() {
        return Err(crate::i18n::t("尚未获得照片库读取权限").to_string());
    }
    objc::rc::autoreleasepool(|| unsafe {
        let options = photo_fetch_options();
        let result: *mut Object =
            msg_send![class!(PHAsset), fetchAssetsWithOptions: options.0];
        if result.is_null() {
            return Err(crate::i18n::t("无法读取照片库").to_string());
        }
        let count: usize = msg_send![result, count];
        if count == 0 && library_unavailable() {
            return Err(crate::i18n::t("无法读取照片库").to_string());
        }
        let mut out = Vec::with_capacity(count.min(200_000));
        for index in 0..count {
            if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                return Err(FETCH_CANCELED_ERROR.to_string());
            }
            let asset: *mut Object = msg_send![result, objectAtIndex: index];
            if asset.is_null() {
                continue;
            }
            let local_id = nsstring_to_string(msg_send![asset, localIdentifier]);
            if local_id.is_empty() {
                continue;
            }
            let is_video = asset_is_video(asset);
            let width: i64 = msg_send![asset, pixelWidth];
            let height: i64 = msg_send![asset, pixelHeight];
            let duration_sec: f64 = msg_send![asset, duration];
            let is_favorite: BOOL = msg_send![asset, isFavorite];
            let created_ms = {
                let date: *mut Object = msg_send![asset, creationDate];
                if date.is_null() {
                    0
                } else {
                    let interval: f64 = msg_send![date, timeIntervalSince1970];
                    if interval.is_finite() && interval > 0.0 {
                        (interval * 1000.0) as i64
                    } else {
                        0
                    }
                }
            };
            // 网格首屏不再逐张访问 PHAssetResource / originalFilename（全库枚举热点）；
            // 导入与原件导出时按需解析真实资源名，原件字节仍由 PHAssetResourceManager 提供。
            let filename = if is_video {
                crate::i18n::t("Apple 视频.mov").to_string()
            } else {
                crate::i18n::t("Apple 照片.jpg").to_string()
            };
            out.push(ApplePhotoAsset {
                local_id,
                filename,
                width: width.max(0) as u32,
                height: height.max(0) as u32,
                duration_ms: if is_video && duration_sec.is_finite() && duration_sec > 0.0 {
                    (duration_sec * 1000.0).round() as u64
                } else {
                    0
                },
                is_video,
                is_favorite: is_favorite == YES,
                created_ms,
                bytes: 0,
            });
        }
        if count != 0 && out.is_empty() {
            return Err(crate::i18n::t("无法读取照片库").to_string());
        }
        Ok(out)
    })
}

#[cfg(fullfold_dev_edition)]
/// 一次性 Dev 测试构建的无界面“只看有无”探针：复用真实源查询条件，
/// 仅在已获得既有读取权限时读取 PHFetchResult.count 并判断是否大于零。
pub(super) fn probe_scope_count_positive() -> Option<bool> {
    objc::rc::autoreleasepool(|| unsafe {
        let options = photo_fetch_options();
        let result: *mut Object =
            msg_send![class!(PHAsset), fetchAssetsWithOptions: options.0];
        if result.is_null() {
            None
        } else {
            let count: usize = msg_send![result, count];
            Some(count > 0)
        }
    })
}

/// 按需读取真实原件文件名（仅导入 / 导出 / 下载时调用，不在网格枚举中逐张调用）。
pub(super) fn original_filename(local_id: &str) -> Option<String> {
    objc::rc::autoreleasepool(|| unsafe {
        let asset = asset_from_id(local_id);
        if asset.is_null() {
            return None;
        }
        let is_video = asset_is_video(asset);
        let resources: *mut Object =
            msg_send![class!(PHAssetResource), assetResourcesForAsset: asset];
        let resource = main_resource(resources, is_video);
        if resource.is_null() {
            return None;
        }
        let filename = nsstring_to_string(msg_send![resource, originalFilename]);
        (!filename.trim().is_empty()).then_some(filename)
    })
}

/// 轻量 O(1) 计数：仅读 PHFetchResult.count，不遍历任何 asset 元数据。
pub(super) fn fetch_asset_count() -> Option<usize> {
    objc::rc::autoreleasepool(|| unsafe {
        let options = photo_fetch_options();
        let result: *mut Object =
            msg_send![class!(PHAsset), fetchAssetsWithOptions: options.0];
        if result.is_null() {
            None
        } else {
            let count: usize = msg_send![result, count];
            (count != 0 || !library_unavailable()).then_some(count)
        }
    })
}

fn cancel_image_request(request_id: i32) {
    if request_id == 0 {
        return;
    }
    unsafe {
        let manager: *mut Object = msg_send![class!(PHImageManager), defaultManager];
        if !manager.is_null() {
            let _: () = msg_send![manager, cancelImageRequest: request_id];
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn request_image(
    local_id: &str,
    target_px: f64,
    content_mode: i64,
    delivery_mode: i64,
    resize_mode: i64,
    network_allowed: bool,
    timeout: Duration,
    cancel: Option<Arc<AtomicBool>>,
    jpeg_quality: f64,
) -> ThumbOutcome {
    if cancel
        .as_ref()
        .is_some_and(|flag| flag.load(Ordering::Relaxed))
    {
        return ThumbOutcome::Canceled;
    }
    let (tx, rx) = mpsc::channel();
    let block = RcBlock::new(move |image: *mut NSImage, info: *mut NSDictionary| {
        let outcome = objc::rc::autoreleasepool(|| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let meta = unsafe { parse_image_result_meta(info) };
                match super::classify_image_result(!image.is_null(), &meta) {
                    super::ImageCallbackDecision::WaitDegraded => None,
                    super::ImageCallbackDecision::Canceled => Some(ThumbOutcome::Canceled),
                    super::ImageCallbackDecision::CloudOnly => Some(ThumbOutcome::CloudOnly),
                    super::ImageCallbackDecision::Failed(message) => {
                        Some(ThumbOutcome::Failed(message))
                    }
                    super::ImageCallbackDecision::EncodeImage => {
                        Some(encode_photo_image(image, jpeg_quality))
                    }
                }
            }))
            .unwrap_or_else(|_| {
                Some(ThumbOutcome::Failed(
                    crate::i18n::t("照片读取回调异常").to_string(),
                ))
            })
        });
        if let Some(outcome) = outcome {
            let _ = tx.send(outcome);
        }
    });
    let (asset_guard, request_id) = objc::rc::autoreleasepool(|| unsafe {
        let asset = asset_from_id(local_id);
        if asset.is_null() {
            return (None, 0i32);
        }
        // 在池 drain 前显式 retain，让 PHAsset 在异步回调期间保持有效所有权。
        let _: () = msg_send![asset, retain];
        let guard = RetainedObject(asset);
        let opts: *mut Object = msg_send![class!(PHImageRequestOptions), new];
        if opts.is_null() {
            return (Some(guard), 0i32);
        }
        let network: BOOL = if network_allowed { YES } else { NO };
        let _: () = msg_send![opts, setNetworkAccessAllowed: network];
        let _: () = msg_send![opts, setDeliveryMode: delivery_mode];
        let _: () = msg_send![opts, setResizeMode: resize_mode];
        let _: () = msg_send![opts, setSynchronous: NO];
        let manager: *mut Object = msg_send![class!(PHImageManager), defaultManager];
        if manager.is_null() {
            let _: () = msg_send![opts, release];
            return (Some(guard), 0i32);
        }
        let size = CGSize {
            width: target_px.max(16.0),
            height: target_px.max(16.0),
        };
        let block_ptr = RcBlock::as_ptr(&block) as *mut Object;
        let request_id: i32 = msg_send![manager,
            requestImageForAsset: asset
            targetSize: size
            contentMode: content_mode
            options: opts
            resultHandler: block_ptr
        ];
        let _: () = msg_send![opts, release];
        (Some(guard), request_id)
    });
    if asset_guard.is_none() || request_id == 0 {
        return ThumbOutcome::Failed(crate::i18n::t("无法创建照片请求").to_string());
    }
    let deadline = Instant::now() + timeout;
    loop {
        if cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            cancel_image_request(request_id);
            return ThumbOutcome::Canceled;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            cancel_image_request(request_id);
            return super::photo_read_timeout_outcome();
        }
        let wait = remaining.min(Duration::from_millis(40));
        match rx.recv_timeout(wait) {
            Ok(outcome) => return outcome,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return ThumbOutcome::Failed(crate::i18n::t("照片读取回调异常").to_string());
            }
        }
    }
    // asset_guard / block 在返回后释放：PHAsset 保持 retain 直到回调结束或取消完成。
}

pub(super) fn thumbnail_jpeg(
    local_id: &str,
    px: u32,
    cancel: Option<Arc<AtomicBool>>,
) -> ThumbOutcome {
    request_image(
        local_id,
        px as f64,
        IMAGE_CONTENT_MODE_ASPECT_FIT,
        DELIVERY_HIGH_QUALITY,
        RESIZE_FAST,
        false,
        Duration::from_secs(12),
        cancel,
        0.85,
    )
}

/// 自动补图目标尺寸缩略图：允许联网但只按目标边长取缩略图，不请求高清预览。
pub(super) fn auto_thumb_jpeg(
    local_id: &str,
    px: u32,
    cancel: Option<Arc<AtomicBool>>,
) -> ThumbOutcome {
    request_image(
        local_id,
        px as f64,
        IMAGE_CONTENT_MODE_ASPECT_FIT,
        DELIVERY_HIGH_QUALITY,
        RESIZE_FAST,
        true,
        Duration::from_secs(20),
        cancel,
        0.85,
    )
}

pub(super) fn preview_jpeg(
    local_id: &str,
    width: u32,
    height: u32,
    cancel: Option<Arc<AtomicBool>>,
) -> ThumbOutcome {
    let max_dim = width.max(height).max(1024).min(4096) as f64;
    request_image(
        local_id,
        max_dim,
        IMAGE_CONTENT_MODE_ASPECT_FIT,
        DELIVERY_HIGH_QUALITY,
        RESIZE_EXACT,
        true,
        Duration::from_secs(60),
        cancel,
        0.92,
    )
}

fn asset_max_edge(local_id: &str) -> f64 {
    objc::rc::autoreleasepool(|| unsafe {
        let asset = asset_from_id(local_id);
        if asset.is_null() {
            return 0.0;
        }
        let width: i64 = msg_send![asset, pixelWidth];
        let height: i64 = msg_send![asset, pixelHeight];
        width.max(height).max(0) as f64
    })
}

/// 转出最大像素分辨率的高质量 JPEG（HEIC/HEIF/AVIF 导入用；不缩到 4096）。
pub(super) fn transcode_photo_jpeg(
    local_id: &str,
    cancel: Option<Arc<AtomicBool>>,
) -> ThumbOutcome {
    let edge = asset_max_edge(local_id);
    let target = if edge >= 16.0 { edge } else { 8192.0 };
    request_image(
        local_id,
        target,
        IMAGE_CONTENT_MODE_ASPECT_FIT,
        DELIVERY_HIGH_QUALITY,
        RESIZE_EXACT,
        true,
        Duration::from_secs(120),
        cancel,
        1.0,
    )
}

pub(super) fn export_original(
    local_id: &str,
    dest: &Path,
    cancel: Option<Arc<AtomicBool>>,
) -> ThumbOutcome {
    let _ = std::fs::remove_file(dest);
    if cancel
        .as_ref()
        .is_some_and(|flag| flag.load(Ordering::Relaxed))
    {
        return ThumbOutcome::Canceled;
    }
    // 防御性创建目标父目录：即使调用方遗漏创建，也交给明确的本地 IO 失败路径。
    if let Some(parent) = dest.parent() {
        if let Err(err) = std::fs::create_dir_all(parent) {
            return ThumbOutcome::Failed(crate::i18n::tf(
                "创建原件导出目录失败：{}",
                &[("0", err.to_string())],
            ));
        }
    }
    let dest_url = NSURL::fileURLWithPath(&NSString::from_str(&dest.to_string_lossy()));
    let (tx, rx) = mpsc::channel();
    let cancel_for_block = cancel.clone();
    let dest_for_block = dest.to_path_buf();
    let block = RcBlock::new(move |error: *mut NSError| {
        if cancel_for_block
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            let _ = std::fs::remove_file(&dest_for_block);
            return;
        }
        let outcome = if error.is_null() {
            ThumbOutcome::Ready(Vec::new())
        } else {
            // SAFETY: 完成回调返回的 NSError 对象在回调栈上有效，仅在当前作用域读取属性。
            let (domain, code, detail) = unsafe {
                let err_obj = error as *mut Object;
                let domain_obj: *mut Object = msg_send![err_obj, domain];
                let code: isize = msg_send![err_obj, code];
                let detail_obj: *mut Object = msg_send![err_obj, localizedDescription];
                (
                    nsstring_to_string(domain_obj),
                    code as i64,
                    nsstring_to_string(detail_obj),
                )
            };
            if export_error_is_cloud(&domain, code) {
                ThumbOutcome::CloudOnly
            } else {
                let detail = if detail.trim().is_empty() {
                    format!("{domain} ({code})")
                } else {
                    detail
                };
                ThumbOutcome::Failed(crate::i18n::tf(
                    "原件导出失败：{}",
                    &[("0", detail)],
                ))
            }
        };
        let _ = tx.send(outcome);
    });
    let (request_ok, resource_guard) = objc::rc::autoreleasepool(|| unsafe {
        let asset = asset_from_id(local_id);
        if asset.is_null() {
            return (false, None);
        }
        let is_video = asset_is_video(asset);
        let resources: *mut Object =
            msg_send![class!(PHAssetResource), assetResourcesForAsset: asset];
        let resource = main_resource(resources, is_video);
        if resource.is_null() {
            return (false, None);
        }
        // 异步写入期间显式持有主资源对象，避免 autoreleasepool drain 后悬垂。
        let _: () = msg_send![resource, retain];
        let guard = RetainedObject(resource);
        let opts: *mut Object = msg_send![class!(PHAssetResourceRequestOptions), new];
        if opts.is_null() {
            return (false, Some(guard));
        }
        let _: () = msg_send![opts, setNetworkAccessAllowed: YES];
        let manager: *mut Object = msg_send![class!(PHAssetResourceManager), defaultManager];
        if manager.is_null() {
            let _: () = msg_send![opts, release];
            return (false, Some(guard));
        }
        let url_ptr = &*dest_url as *const NSURL as *mut Object;
        let block_ptr = RcBlock::as_ptr(&block) as *mut Object;
        let _: () = msg_send![manager,
            writeDataForAssetResource: resource
            toFile: url_ptr
            options: opts
            completionHandler: block_ptr
        ];
        let _: () = msg_send![opts, release];
        (true, Some(guard))
    });
    let _resource_guard = resource_guard;
    if !request_ok {
        return ThumbOutcome::Failed(crate::i18n::t("无法请求照片原件").to_string());
    }
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        if cancel
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
        {
            let _ = std::fs::remove_file(dest);
            return ThumbOutcome::Canceled;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            let _ = std::fs::remove_file(dest);
            return ThumbOutcome::Failed(crate::i18n::t("等待照片原件超时").to_string());
        }
        let wait = remaining.min(Duration::from_millis(40));
        match rx.recv_timeout(wait) {
            Ok(ThumbOutcome::Ready(_)) if dest.is_file() => return ThumbOutcome::Ready(Vec::new()),
            Ok(ThumbOutcome::Ready(_)) => {
                return ThumbOutcome::Failed(crate::i18n::t("原件写入失败").to_string())
            }
            Ok(other) => return other,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return ThumbOutcome::Failed(crate::i18n::t("原件写入回调异常").to_string());
            }
        }
    }
}
