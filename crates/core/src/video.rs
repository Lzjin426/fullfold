//! 本地视频探测：显示尺寸、时长与封面帧。
//!
//! 只有 macOS 用 AVFoundation 完整实现；其他平台直接报「不支持」，导入链路据此拒收视频。

use std::path::Path;

use image::DynamicImage;

#[cfg(not(target_os = "macos"))]
use crate::api::CoreError;
use crate::api::Result;

/// 可导入的视频扩展名（AVFoundation 原生支持的容器），小写、不带点。
const VIDEO_EXTS: [&str; 3] = ["mp4", "mov", "m4v"];

/// 常见但 AVFoundation 无法原生解码的视频扩展名；显式导入时给出明确原因。
const UNSUPPORTED_VIDEO_EXTS: [&str; 2] = ["webm", "mkv"];

/// 封面帧长边上限；只用于缩略图、调色板与预览首帧，不必保留原始分辨率。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const POSTER_MAX_EDGE: f64 = 2048.0;

/// 扩展名是否为可导入的视频。
pub(crate) fn is_video_ext(ext: &str) -> bool {
    let ext = ext.to_lowercase();
    VIDEO_EXTS.contains(&ext.as_str())
}

/// 扩展名是否为已知但不支持的视频容器。
pub(crate) fn is_unsupported_video_ext(ext: &str) -> bool {
    let ext = ext.to_lowercase();
    UNSUPPORTED_VIDEO_EXTS.contains(&ext.as_str())
}

/// 视频探测结果。
pub(crate) struct VideoProbe {
    /// 应用轨道旋转变换后的显示宽度（像素）。
    pub width: u32,
    /// 应用轨道旋转变换后的显示高度（像素）。
    pub height: u32,
    /// 时长，毫秒；容器未声明时为 0。
    pub duration_ms: u64,
    /// 已按显示方向旋转的封面帧，用于写 `poster.jpg` 与提取调色板。
    pub poster: DynamicImage,
}

/// 探测视频文件；文件损坏、没有视频轨道或当前平台不支持时返回错误。
#[cfg(target_os = "macos")]
pub(crate) fn probe(path: &Path) -> Result<VideoProbe> {
    objc2::rc::autoreleasepool(|_| macos::probe(path))
}

/// 探测视频文件；当前平台不支持视频导入。
#[cfg(not(target_os = "macos"))]
pub(crate) fn probe(path: &Path) -> Result<VideoProbe> {
    let _ = path;
    Err(CoreError::Unsupported("此平台暂不支持视频导入".to_string()))
}

#[cfg(target_os = "macos")]
mod macos {
    use std::ffi::c_void;
    use std::path::Path;

    use image::{DynamicImage, RgbaImage};
    use objc2_av_foundation::{AVAssetImageGenerator, AVMediaTypeVideo, AVURLAsset};
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_core_graphics::{
        CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    };
    use objc2_core_media::CMTime;
    use objc2_foundation::{NSString, NSURL};

    use super::{POSTER_MAX_EDGE, VideoProbe};
    use crate::api::{CoreError, Result};

    /// 取封面帧的位置：避开开头常见的黑帧，但不超过视频时长。
    const POSTER_AT_SECONDS: f64 = 1.0;

    #[allow(deprecated)]
    pub(super) fn probe(path: &Path) -> Result<VideoProbe> {
        let path_str = path
            .to_str()
            .ok_or_else(|| CoreError::Unsupported("视频路径不是合法 UTF-8".to_string()))?;
        let url = NSURL::fileURLWithPath(&NSString::from_str(path_str));
        let asset = unsafe { AVURLAsset::URLAssetWithURL_options(&url, None) };

        let media_type = unsafe { AVMediaTypeVideo }
            .ok_or_else(|| CoreError::Unsupported("AVFoundation 不可用".to_string()))?;
        let tracks = unsafe { asset.tracksWithMediaType(media_type) };
        let Some(track) = tracks.firstObject() else {
            return Err(CoreError::Unsupported(
                "无法读取视频：文件损坏或没有视频轨道".to_string(),
            ));
        };

        // 旋转后的显示尺寸：把自然尺寸矩形套上轨道变换，取外接框的绝对宽高。
        let natural = unsafe { track.naturalSize() };
        let transform = unsafe { track.preferredTransform() };
        let display_w = (natural.width * transform.a + natural.height * transform.c).abs();
        let display_h = (natural.width * transform.b + natural.height * transform.d).abs();
        let width = display_w.round() as u32;
        let height = display_h.round() as u32;
        let has_size = width > 0 && height > 0;
        if !has_size {
            return Err(CoreError::Unsupported(
                "无法读取视频：视频尺寸无效".to_string(),
            ));
        }

        let seconds = unsafe { asset.duration().seconds() };
        let duration_valid = seconds.is_finite() && seconds > 0.0;
        let duration_ms = if duration_valid {
            (seconds * 1000.0).round() as u64
        } else {
            0
        };

        // 避开开头常见的黑帧，但不超过视频时长的一半。
        let poster_at = if duration_valid {
            POSTER_AT_SECONDS.min(seconds / 2.0)
        } else {
            0.0
        };
        let poster = poster_frame(&asset, poster_at)?;
        Ok(VideoProbe {
            width,
            height,
            duration_ms,
            poster,
        })
    }

    #[allow(deprecated)]
    fn poster_frame(asset: &AVURLAsset, at_seconds: f64) -> Result<DynamicImage> {
        let generator = unsafe { AVAssetImageGenerator::assetImageGeneratorWithAsset(asset) };
        unsafe {
            generator.setAppliesPreferredTrackTransform(true);
            generator.setMaximumSize(CGSize {
                width: POSTER_MAX_EDGE,
                height: POSTER_MAX_EDGE,
            });
        }
        let requested = unsafe { CMTime::with_seconds(at_seconds, 600) };
        let image = unsafe {
            generator.copyCGImageAtTime_actualTime_error(requested, std::ptr::null_mut())
        }
        .map_err(|error| {
            CoreError::Unsupported(format!(
                "无法生成视频封面：{}",
                error.localizedDescription()
            ))
        })?;
        cg_image_to_rgba(&image)
    }

    /// 把 CGImage 画进自有的 RGBA 缓冲区，转成 `image` crate 的图像。
    fn cg_image_to_rgba(image: &CGImage) -> Result<DynamicImage> {
        let width = CGImage::width(Some(image));
        let height = CGImage::height(Some(image));
        let has_pixels = width > 0 && height > 0;
        if !has_pixels {
            return Err(CoreError::Unsupported("视频封面为空".to_string()));
        }
        let bytes_per_row = width * 4;
        let mut pixels = vec![0u8; bytes_per_row * height];
        let space = CGColorSpace::new_device_rgb()
            .ok_or_else(|| CoreError::Unsupported("无法创建 RGB 色彩空间".to_string()))?;
        let context = unsafe {
            CGBitmapContextCreate(
                pixels.as_mut_ptr().cast::<c_void>(),
                width,
                height,
                8,
                bytes_per_row,
                Some(&space),
                CGImageAlphaInfo::PremultipliedLast.0,
            )
        }
        .ok_or_else(|| CoreError::Unsupported("无法创建位图上下文".to_string()))?;
        let rect = CGRect {
            origin: CGPoint { x: 0.0, y: 0.0 },
            size: CGSize {
                width: width as f64,
                height: height as f64,
            },
        };
        CGContext::draw_image(Some(&context), rect, Some(image));
        drop(context);
        let rgba = RgbaImage::from_raw(width as u32, height as u32, pixels)
            .ok_or_else(|| CoreError::Unsupported("视频封面像素长度不符".to_string()))?;
        Ok(DynamicImage::ImageRgba8(rgba))
    }
}
