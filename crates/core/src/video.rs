//! 本地视频探测：显示尺寸、时长与封面帧。
//!
//! macOS 走 AVFoundation（AVURLAsset + AVAssetImageGenerator）；Windows 走 Media
//! Foundation（IMFSourceReader，硬件/系统 MFT 解码）。其他平台直接报「不支持」，
//! 导入链路据此拒收视频。

use std::path::Path;

use image::DynamicImage;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
use crate::api::CoreError;
use crate::api::Result;

/// 可导入的视频扩展名（两端原生支持的容器），小写、不带点。
const VIDEO_EXTS: [&str; 3] = ["mp4", "mov", "m4v"];

/// 常见但两端无法原生解码的视频扩展名；显式导入时给出明确原因。
const UNSUPPORTED_VIDEO_EXTS: [&str; 2] = ["webm", "mkv"];

/// 封面帧长边上限；只用于缩略图、调色板与预览首帧，不必保留原始分辨率。
#[cfg_attr(
    not(any(target_os = "macos", target_os = "windows")),
    allow(dead_code)
)]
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

/// 探测视频文件；文件损坏、没有视频轨道或当前平台不支持时返回错误。
#[cfg(target_os = "windows")]
pub(crate) fn probe(path: &Path) -> Result<VideoProbe> {
    windows_mf::probe(path)
}

/// 探测视频文件；当前平台不支持视频导入。
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub(crate) fn probe(path: &Path) -> Result<VideoProbe> {
    let _ = path;
    Err(CoreError::Unsupported("此平台暂不支持视频导入".to_string()))
}

/// 按长边上限等比缩小封面帧。
#[cfg_attr(
    not(any(target_os = "macos", target_os = "windows")),
    allow(dead_code)
)]
fn fit_poster(poster: DynamicImage) -> DynamicImage {
    let max_edge = poster.width().max(poster.height());
    if f64::from(max_edge) <= POSTER_MAX_EDGE {
        return poster;
    }
    let scale = POSTER_MAX_EDGE / f64::from(max_edge);
    let width = (f64::from(poster.width()) * scale).round().max(1.0) as u32;
    let height = (f64::from(poster.height()) * scale).round().max(1.0) as u32;
    poster.resize_exact(width, height, image::imageops::FilterType::Triangle)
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

    use super::{VideoProbe, POSTER_MAX_EDGE};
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
            poster: super::fit_poster(poster),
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

#[cfg(target_os = "windows")]
mod windows_mf {
    //! Windows Media Foundation 实现（IMFSourceReader → RGB32 封面帧）。
    //!
    //! 关键坑位（详见契约 4.2）：
    //! - COM 只在 S_OK/S_FALSE 时配对 `CoUninitialize`，`RPC_E_CHANGED_MODE` 视为成功；
    //! - `MFStartup` 进程内只做一次（`OnceLock`），不能被并发导入互相拆掉；
    //! - 先在 `SetCurrentMediaType` 之前读 `GetNativeMediaType` 拿旋转角与尺寸；
    //! - RGB32 的步长可能为负（bottom-up DIB），按行复制并做 BGRX→RGBA；
    //! - 短片 seek 到片尾会直接 EOF，必须回退到第 1 帧。

    use std::path::Path;
    use std::sync::OnceLock;

    use image::{DynamicImage, RgbaImage};
    use windows::core::{GUID, HSTRING};
    use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
    use windows::Win32::Media::MediaFoundation::{
        IMFMediaBuffer, IMFMediaType, IMFSourceReader, MFCreateAttributes, MFCreateMediaType,
        MFCreateSourceReaderFromURL, MFStartup, MFVideoFormat_RGB32, MF_MT_DEFAULT_STRIDE,
        MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_MT_VIDEO_ROTATION,
        MFMediaType_Video, MF_PD_DURATION, MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED,
        MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READER_ALL_STREAMS,
        MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING,
        MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READER_MEDIASOURCE, MFSTARTUP_LITE,
        MF_VERSION,
    };
    use windows::Win32::System::Com::StructuredStorage::{
        PropVariantClear, PropVariantToUInt64, PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0,
        PROPVARIANT_0_0_0,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};
    use windows::Win32::System::Variant::{VT_I8, VARENUM};

    use super::{VideoProbe, POSTER_MAX_EDGE};
    use crate::api::{CoreError, Result};

    /// 取封面帧的位置：避开开头常见的黑帧，但不超过视频时长的一半。
    const POSTER_AT_SECONDS: f64 = 1.0;

    fn win_err(error: windows::core::Error) -> CoreError {
        CoreError::Unsupported(format!("无法读取视频：{}", error.message()))
    }

    /// COM 初始化守卫：只在 S_OK / S_FALSE 时配对反初始化。
    struct ComGuard {
        uninit: bool,
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.uninit {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn ensure_com() -> ComGuard {
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_ok() {
            // S_OK / S_FALSE 都需要配对 CoUninitialize。
            return ComGuard { uninit: true };
        }
        if hr == RPC_E_CHANGED_MODE {
            // 线程已被 UI / 测试以 STA 初始化：视为可用，但不配对反初始化。
            return ComGuard { uninit: false };
        }
        ComGuard { uninit: false }
    }

    /// Media Foundation 进程内只启动一次；失败也缓存，避免反复重试。
    fn ensure_mf() -> Result<()> {
        static STARTED: OnceLock<std::result::Result<(), String>> = OnceLock::new();
        STARTED
            .get_or_init(|| unsafe {
                MFStartup(MF_VERSION, MFSTARTUP_LITE)
                    .map_err(|error| error.message().to_string())
            })
            .clone()
            .map_err(|message| {
                CoreError::Unsupported(format!("无法初始化视频解码：{message}"))
            })
    }

    fn stream() -> u32 {
        MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32
    }

    /// 读 `MF_MT_FRAME_SIZE`：高 32 位宽、低 32 位高。
    fn frame_size(media_type: &IMFMediaType) -> Result<(u32, u32)> {
        let packed = unsafe { media_type.GetUINT64(&MF_MT_FRAME_SIZE) }.map_err(win_err)?;
        let width = (packed >> 32) as u32;
        let height = (packed & 0xFFFF_FFFF) as u32;
        if width == 0 || height == 0 {
            return Err(CoreError::Unsupported(
                "无法读取视频：视频尺寸无效".to_string(),
            ));
        }
        Ok((width, height))
    }

    fn mediasource_position(hns: i64) -> PROPVARIANT {
        let mut value = PROPVARIANT::default();
        value.Anonymous = PROPVARIANT_0 {
            Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VARENUM(VT_I8.0),
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: PROPVARIANT_0_0_0 {
                    hVal: hns.max(0),
                },
            }),
        };
        value
    }

    struct Reader {
        inner: IMFSourceReader,
        duration_ms: u64,
        native_width: u32,
        native_height: u32,
        rotation: u32,
    }

    impl Reader {
        fn open(path: &Path) -> Result<Self> {
            // HSTRING 走 UTF-16；非 UTF-8 路径用有损转换，至少不会 panic。
            let url = HSTRING::from(path.to_string_lossy().to_string());
            let mut attributes = None;
            unsafe { MFCreateAttributes(&mut attributes, 1) }.map_err(win_err)?;
            let attributes = attributes
                .ok_or_else(|| CoreError::Unsupported("无法初始化视频属性".to_string()))?;
            unsafe {
                attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)
            }
            .map_err(win_err)?;
            let inner = unsafe { MFCreateSourceReaderFromURL(&url, &attributes) }
                .map_err(|_| {
                    CoreError::Unsupported(
                        "无法读取视频：文件损坏或格式不受支持".to_string(),
                    )
                })?;
            // 只要视频流，音频/字幕流全部关掉。
            unsafe {
                inner.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)
            }
            .map_err(win_err)?;
            unsafe { inner.SetStreamSelection(stream(), true) }.map_err(|_| {
                CoreError::Unsupported("无法读取视频：文件损坏或没有视频轨道".to_string())
            })?;

            // 必须在 SetCurrentMediaType 之前读原生媒体类型：之后拿到的已是 RGB32。
            let native = unsafe { inner.GetNativeMediaType(stream(), 0) }.map_err(|_| {
                CoreError::Unsupported("无法读取视频：文件损坏或没有视频轨道".to_string())
            })?;
            let (native_width, native_height) = frame_size(&native)?;
            let rotation = unsafe { native.GetUINT32(&MF_MT_VIDEO_ROTATION) }.unwrap_or(0);

            let duration_ms = unsafe {
                inner.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
            }
            .ok()
            .map(|mut prop| {
                let value = unsafe { PropVariantToUInt64(&prop) }.unwrap_or(0) as i64;
                let _ = unsafe { PropVariantClear(&mut prop) };
                value
            })
            .map(|hns| ((hns.max(0) as u64) + 5_000) / 10_000)
            .unwrap_or(0);

            Ok(Self {
                inner,
                duration_ms,
                native_width,
                native_height,
                rotation,
            })
        }

        /// 切到 RGB32 输出；解码尺寸在 `read_frame` 里按实际媒体类型刷新。
        fn configure_rgb32(&self) -> Result<()> {
            let media_type = unsafe { MFCreateMediaType() }.map_err(win_err)?;
            unsafe {
                media_type.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            }
            .map_err(win_err)?;
            unsafe {
                media_type.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
            }
            .map_err(win_err)?;
            unsafe { self.inner.SetCurrentMediaType(stream(), None, &media_type) }
                .map_err(win_err)?;
            Ok(())
        }

        /// 跳到指定时间点；失败不致命（短片/容器不支持 seek 时读第 1 帧即可）。
        fn seek(&self, hns: i64) -> bool {
            let position = mediasource_position(hns);
            let time_format = GUID::zeroed();
            unsafe { self.inner.SetCurrentPosition(&time_format, &position) }.is_ok()
        }

        /// 读一帧 RGB32；EOF 但没有样本时返回 `Ok(None)`。
        ///
        /// 解码器可能在任意一次 `ReadSample` 上切像素格式（`CURRENTMEDIATYPECHANGED`）：
        /// 此时刷新解码尺寸，但**不丢**同一次调用已经返回的样本，否则会白读一帧甚至误判 EOF。
        fn read_frame(&self) -> Result<Option<RgbaImage>> {
            let mut width = self.native_width;
            let mut height = self.native_height;
            let mut sample = None;
            for _ in 0..32 {
                let mut flags = 0u32;
                let mut actual_stream = 0u32;
                let mut current = None;
                unsafe {
                    self.inner.ReadSample(
                        stream(),
                        0,
                        Some(&mut actual_stream),
                        Some(&mut flags),
                        None,
                        Some(&mut current),
                    )
                }
                .map_err(win_err)?;
                let type_changed =
                    flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0;
                if type_changed {
                    if let Ok(media_type) = unsafe { self.inner.GetCurrentMediaType(stream()) } {
                        if let Ok((w, h)) = frame_size(&media_type) {
                            // RGB32 转换器会把高度补齐到 16 的倍数（36 → 48）：
                            // 只有真正变小的解码尺寸才采纳，否则封面会多出黑边。
                            if w > 0 && h > 0 && w <= self.native_width && h <= self.native_height {
                                width = w;
                                height = h;
                            }
                        }
                    }
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 && current.is_none() {
                    return Ok(None);
                }
                // 类型变更且本次没给样本，才需要再读一次。
                if type_changed && current.is_none() {
                    continue;
                }
                if let Some(found) = current {
                    sample = Some(found);
                    break;
                }
            }
            let Some(sample) = sample else {
                return Ok(None);
            };

            let buffer: IMFMediaBuffer = unsafe { sample.ConvertToContiguousBuffer() }
                .map_err(win_err)?;
            // Lock 必须成对释放：用 guard 保证中途 `?` 返回也不会遗漏 Unlock。
            let locked = BufferLock::new(&buffer)?;
            let stride = self
                .read_stride()
                .or_else(|| i32::try_from(width).ok()?.checked_mul(4))
                .filter(|v| *v != 0)
                .ok_or_else(|| {
                    CoreError::Unsupported("无法读取视频：像素步长无效".to_string())
                })?;
            let rgba = copy_rgb32_to_rgba(locked.bytes, locked.len, width, height, stride);
            match rgba {
                Some(image) => Ok(Some(image)),
                None => Err(CoreError::Unsupported(
                    "无法读取视频：封面像素长度不符".to_string(),
                )),
            }
        }

        fn read_stride(&self) -> Option<i32> {
            let current = unsafe { self.inner.GetCurrentMediaType(stream()) }.ok()?;
            let stride = unsafe { current.GetUINT32(&MF_MT_DEFAULT_STRIDE) }.ok()?;
            if stride == 0 {
                return None;
            }
            Some(stride as i32)
        }
    }

    /// `IMFMediaBuffer::Lock` 的 RAII 守卫：任何路径退出都会 `Unlock`。
    struct BufferLock<'a> {
        buffer: &'a IMFMediaBuffer,
        bytes: *mut u8,
        len: u32,
    }

    impl<'a> BufferLock<'a> {
        fn new(buffer: &'a IMFMediaBuffer) -> Result<Self> {
            let mut bytes: *mut u8 = std::ptr::null_mut();
            let mut len = 0u32;
            let mut max_len = 0u32;
            unsafe { buffer.Lock(&mut bytes, Some(&mut max_len), Some(&mut len)) }
                .map_err(win_err)?;
            Ok(Self { buffer, bytes, len })
        }
    }

    impl Drop for BufferLock<'_> {
        fn drop(&mut self) {
            // 解锁失败没有补救手段，也不能在 Drop 里 panic。
            unsafe {
                let _ = self.buffer.Unlock();
            }
        }
    }

    /// 把 RGB32（`[B,G,R,X]`，步长可负）转成 RGBA。
    fn copy_rgb32_to_rgba(
        base: *const u8,
        len: u32,
        width: u32,
        height: u32,
        stride: i32,
    ) -> Option<RgbaImage> {
        if width == 0 || height == 0 || base.is_null() || stride == 0 {
            return None;
        }
        let w = width as usize;
        let h = height as usize;
        let abs_stride = stride.unsigned_abs() as usize;
        let row_bytes = w.checked_mul(4)?;
        // 步长必须至少放得下一行像素，否则逐行读取会越界。
        if abs_stride < row_bytes {
            return None;
        }
        let needed = abs_stride.checked_mul(h - 1)?.checked_add(row_bytes)?;
        if (len as usize) < needed {
            return None;
        }
        let total = w.checked_mul(h)?.checked_mul(4)?;
        let mut pixels = vec![0u8; total];
        for row in 0..h {
            // 负 stride 是 bottom-up DIB：内存第一行是图像最后一行。
            let src_row = if stride >= 0 { row } else { h - 1 - row };
            let src = unsafe { base.add(src_row * abs_stride) };
            for col in 0..w {
                let src_px = unsafe { src.add(col * 4) };
                let dst = (row * w + col) * 4;
                unsafe {
                    pixels[dst] = *src_px.add(2); // R
                    pixels[dst + 1] = *src_px.add(1); // G
                    pixels[dst + 2] = *src_px.add(0); // B
                }
                pixels[dst + 3] = 255;
            }
        }
        RgbaImage::from_raw(width, height, pixels)
    }

    #[cfg(test)]
    mod copy_tests {
        use super::copy_rgb32_to_rgba;

        /// 2×1 的白黑两像素，BGRX 排列。
        fn two_pixels() -> Vec<u8> {
            vec![255, 255, 255, 0, 0, 0, 0, 0]
        }

        #[test]
        fn top_down_stride_is_respected() {
            let bytes = two_pixels();
            let image = copy_rgb32_to_rgba(bytes.as_ptr(), bytes.len() as u32, 2, 1, 8).unwrap();
            assert_eq!(image.get_pixel(0, 0).0, [255, 255, 255, 255]);
            assert_eq!(image.get_pixel(1, 0).0, [0, 0, 0, 255]);
        }

        #[test]
        fn negative_stride_reads_bottom_up() {
            // 内存行序与图像相反：第一行是图像的最后一行（黑），第二行是白；每行 8 字节对齐。
            let bytes = [0u8, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 0];
            let image = copy_rgb32_to_rgba(bytes.as_ptr(), bytes.len() as u32, 1, 2, -8).unwrap();
            assert_eq!(image.get_pixel(0, 0).0, [255, 255, 255, 255]);
            assert_eq!(image.get_pixel(0, 1).0, [0, 0, 0, 255]);
        }

        #[test]
        fn stride_smaller_than_row_is_rejected() {
            let bytes = two_pixels();
            assert!(copy_rgb32_to_rgba(bytes.as_ptr(), bytes.len() as u32, 2, 1, 4).is_none());
            assert!(copy_rgb32_to_rgba(bytes.as_ptr(), bytes.len() as u32, 2, 1, 0).is_none());
        }

        #[test]
        fn short_buffer_and_overflow_do_not_panic() {
            let bytes = two_pixels();
            assert!(copy_rgb32_to_rgba(bytes.as_ptr(), 4, 2, 1, 8).is_none());
            // 宽高乘以 4 超出 usize：用 checked 运算直接判 None，而不是 panic。
            assert!(copy_rgb32_to_rgba(bytes.as_ptr(), u32::MAX, u32::MAX, 2, i32::MAX).is_none());
            assert!(copy_rgb32_to_rgba(std::ptr::null(), 8, 2, 1, 8).is_none());
        }
    }

    /// 按容器旋转角旋转封面帧（90 / 180 / 270，其他角度不转）。
    fn apply_rotation(image: DynamicImage, rotation: u32) -> DynamicImage {
        match rotation % 360 {
            90 => image.rotate90(),
            180 => image.rotate180(),
            270 => image.rotate270(),
            _ => image,
        }
    }

    pub(super) fn probe(path: &Path) -> Result<VideoProbe> {
        let _com = ensure_com();
        ensure_mf()?;
        let reader = Reader::open(path)?;
        reader.configure_rgb32()?;

        let poster_at = if reader.duration_ms > 0 {
            POSTER_AT_SECONDS.min(reader.duration_ms as f64 / 2000.0)
        } else {
            0.0
        };
        let mut frame = None;
        if poster_at > 0.0 {
            let hns = (poster_at * 1e7).round() as i64;
            // 短片 seek 到片尾会直接 EOF：失败或没样本时回退第 1 帧。
            if reader.seek(hns) {
                frame = reader.read_frame()?;
            }
        }
        if frame.is_none() {
            let _ = reader.seek(0);
            frame = reader.read_frame()?;
        }
        let Some(frame) = frame else {
            return Err(CoreError::Unsupported(
                "无法生成视频封面：没有可解码的帧".to_string(),
            ));
        };
        let _ = MF_SOURCE_READERF_ENDOFSTREAM;

        let poster = super::fit_poster(apply_rotation(DynamicImage::ImageRgba8(frame), reader.rotation));
        // 显示尺寸按旋转角交换宽高（cover 帧旋转后尺寸与之一致）。
        let rotated = matches!(reader.rotation % 360, 90 | 270);
        let (width, height) = if rotated {
            (reader.native_height, reader.native_width)
        } else {
            (reader.native_width, reader.native_height)
        };
        let _ = POSTER_MAX_EDGE;
        let _ = GUID::zeroed;
        Ok(VideoProbe {
            width,
            height,
            duration_ms: reader.duration_ms,
            poster,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{is_unsupported_video_ext, is_video_ext};

    #[test]
    fn video_extensions_are_case_insensitive() {
        assert!(is_video_ext("MP4"));
        assert!(is_video_ext("mov"));
        assert!(is_video_ext("M4V"));
        assert!(!is_video_ext("webm"));
        assert!(is_unsupported_video_ext("WebM"));
        assert!(is_unsupported_video_ext("mkv"));
        assert!(!is_unsupported_video_ext("mp4"));
    }
}
