//! 本地视频元数据与封面帧探测（时长/宽高/封面）。
//!
//! macOS 走 AVFoundation（零新 crate），非 macOS 返回空桩；找不到信息时 UI 优雅降级。

use std::path::Path;

/// 探测到的视频基础元数据。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct VideoMeta {
    pub width: u32,
    pub height: u32,
    pub duration_ms: u64,
}

/// 把视频轨道的 `preferredTransform` 应用到自然尺寸，得到编码旋转后的显示宽高。
///
/// `naturalSize` 只是编码像素尺寸（竖拍 iPhone 实况常为横向 1920×1080），
/// 必须与 `preferredTransform`（`a,b,c,d` 四个线性分量）复合后再作为舞台宽高，
/// 否则竖拍会被当横屏生成黑框。非法/零尺寸回退原值。
pub(crate) fn oriented_video_size(
    width: u32,
    height: u32,
    a: f64,
    b: f64,
    c: f64,
    d: f64,
) -> (u32, u32) {
    if width == 0 || height == 0 || ![a, b, c, d].iter().all(|v| v.is_finite()) {
        return (width, height);
    }
    let w = (width as f64).mul_add(a, c * height as f64);
    let h = (width as f64).mul_add(b, d * height as f64);
    let out_w = w.abs().round();
    let out_h = h.abs().round();
    if out_w <= 0.0 || out_h <= 0.0 || out_w > u32::MAX as f64 || out_h > u32::MAX as f64 {
        return (width, height);
    }
    (out_w as u32, out_h as u32)
}

#[cfg(target_os = "macos")]
pub(crate) fn probe_video(path: &Path) -> Option<VideoMeta> {
    macos::probe(path)
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn probe_video(_path: &Path) -> Option<VideoMeta> {
    None
}

#[cfg(target_os = "macos")]
pub(crate) fn video_poster_jpeg(path: &Path, max_px: u32) -> Option<Vec<u8>> {
    macos::poster(path, max_px)
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn video_poster_jpeg(_path: &Path, _max_px: u32) -> Option<Vec<u8>> {
    None
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::c_void;
    use std::path::Path;

    use objc::runtime::{BOOL, Object, YES};
    use objc::{class, msg_send, sel, sel_impl};
    use objc2_foundation::{NSString, NSURL};

    use super::VideoMeta;
    use crate::platform::macos_cg::encode_cg_image_jpeg;

    #[link(name = "AVFoundation", kind = "framework")]
    unsafe extern "C" {}
    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGImageRelease(image: *mut c_void);
    }
    #[link(name = "CoreMedia", kind = "framework")]
    unsafe extern "C" {
        fn CMTimeGetSeconds(time: CMTime) -> f64;
        fn CMTimeMakeWithSeconds(seconds: f64, preferred_timescale: i32) -> CMTime;
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGSize {
        width: f64,
        height: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGAffineTransform {
        a: f64,
        b: f64,
        c: f64,
        d: f64,
        tx: f64,
        ty: f64,
    }

    unsafe impl objc::Encode for CGSize {
        fn encode() -> objc::Encoding {
            // SAFETY: 64 位 macOS 上 CGSize 编码固定为两个 double。
            unsafe { objc::Encoding::from_str("{CGSize=dd}") }
        }
    }

    unsafe impl objc::Encode for CGAffineTransform {
        fn encode() -> objc::Encoding {
            // SAFETY: 与 CoreGraphics `CGAffineTransform` 的 6 个 CGFloat 字段布局一致。
            unsafe { objc::Encoding::from_str("{CGAffineTransform=dddddd}") }
        }
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CMTime {
        value: i64,
        timescale: i32,
        flags: u32,
        epoch: i64,
    }

    unsafe impl objc::Encode for CMTime {
        fn encode() -> objc::Encoding {
            // SAFETY: CMTime 编码固定为 value/timescale/flags/epoch。
            unsafe { objc::Encoding::from_str("{CMTime=qiIq}") }
        }
    }

    unsafe fn asset_for(path: &Path) -> *mut Object {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()));
        let url_ptr = &*url as *const NSURL as *mut Object;
        unsafe {
            let asset: *mut Object = msg_send![class!(AVURLAsset), URLAssetWithURL: url_ptr options: std::ptr::null_mut::<Object>()];
            asset
        }
    }

    pub(super) fn probe(path: &Path) -> Option<VideoMeta> {
        objc::rc::autoreleasepool(|| unsafe {
            let asset = asset_for(path);
            if asset.is_null() {
                return None;
            }
            let time: CMTime = msg_send![asset, duration];
            let seconds = CMTimeGetSeconds(time);
            let duration_ms = if seconds.is_finite() && seconds > 0.0 {
                (seconds * 1000.0).round() as u64
            } else {
                0
            };
            let media_type = NSString::from_str("vide");
            let mt_ptr = &*media_type as *const NSString as *mut Object;
            let tracks: *mut Object = msg_send![asset, tracksWithMediaType: mt_ptr];
            let mut width = 0u32;
            let mut height = 0u32;
            if !tracks.is_null() {
                let count: usize = msg_send![tracks, count];
                if count > 0 {
                    let track: *mut Object = msg_send![tracks, firstObject];
                    if !track.is_null() {
                        let size: CGSize = msg_send![track, naturalSize];
                        if size.width.is_finite() && size.height.is_finite() {
                            let natural_w = size.width.abs().round() as u32;
                            let natural_h = size.height.abs().round() as u32;
                            let transform: CGAffineTransform =
                                msg_send![track, preferredTransform];
                            (width, height) = super::oriented_video_size(
                                natural_w,
                                natural_h,
                                transform.a,
                                transform.b,
                                transform.c,
                                transform.d,
                            );
                        }
                    }
                }
            }
            Some(VideoMeta {
                width,
                height,
                duration_ms,
            })
        })
    }

    pub(super) fn poster(path: &Path, max_px: u32) -> Option<Vec<u8>> {
        objc::rc::autoreleasepool(|| unsafe {
            let asset = asset_for(path);
            if asset.is_null() {
                return None;
            }
            let generator: *mut Object =
                msg_send![class!(AVAssetImageGenerator), assetImageGeneratorWithAsset: asset];
            if generator.is_null() {
                return None;
            }
            let _: () = msg_send![generator, setAppliesPreferredTrackTransform: YES];
            let px = max_px.clamp(64, 2048) as f64;
            let _: () = msg_send![generator, setMaximumSize: CGSize { width: px, height: px }];
            let duration: CMTime = msg_send![asset, duration];
            let seconds = CMTimeGetSeconds(duration);
            let duration_ms = if seconds.is_finite() && seconds > 0.0 {
                (seconds * 1000.0).round() as u64
            } else {
                0
            };
            // 与 core 抽帧同一套候选时间点与近黑阈值：跳过片头黑场再取首个有效帧。
            for position in fullfold_core::video::poster_frame_positions(duration_ms) {
                let time = CMTimeMakeWithSeconds(position, 600);
                let mut actual = CMTime {
                    value: 0,
                    timescale: 0,
                    flags: 0,
                    epoch: 0,
                };
                let mut error: *mut Object = std::ptr::null_mut();
                let cg: *mut c_void = msg_send![generator,
                    copyCGImageAtTime: time
                    actualTime: &mut actual as *mut CMTime
                    error: &mut error as *mut *mut Object
                ];
                if cg.is_null() {
                    continue;
                }
                let bytes = encode_cg_image_jpeg(cg).ok();
                CGImageRelease(cg);
                let Some(bytes) = bytes else {
                    continue;
                };
                let usable = image::load_from_memory(&bytes)
                    .is_ok_and(|frame| !fullfold_core::video::image_is_near_black(&frame));
                if usable {
                    return Some(bytes);
                }
            }
            None
        })
    }
}

#[cfg(test)]
mod tests {
    use super::oriented_video_size;

    #[test]
    fn preferred_transform_swaps_portrait_and_keeps_landscape() {
        // 竖拍 iPhone：natural 1920×1080 + 90° 旋转矩阵 (0,1,-1,0)。
        assert_eq!(oriented_video_size(1920, 1080, 0.0, 1.0, -1.0, 0.0), (1080, 1920));
        // 横拍：单位矩阵。
        assert_eq!(oriented_video_size(1920, 1080, 1.0, 0.0, 0.0, 1.0), (1920, 1080));
        // 180° 翻转尺寸不变。
        assert_eq!(oriented_video_size(1920, 1080, -1.0, 0.0, 0.0, -1.0), (1920, 1080));
        // 未知/非法尺寸与变换安全回退。
        assert_eq!(oriented_video_size(0, 0, 0.0, 1.0, -1.0, 0.0), (0, 0));
        assert_eq!(oriented_video_size(1920, 1080, f64::NAN, 0.0, 0.0, 1.0), (1920, 1080));
    }
}
