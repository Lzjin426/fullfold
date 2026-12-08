//! 预览内嵌视频播放（仅 macOS）：`AVPlayer` 负责解码与声音，
//! `AVPlayerItemVideoOutput` 输出 Metal 兼容的 420f 双平面像素缓冲，
//! 由主线程每帧拉取后交给 GPUI `surface()` 绘制。

use std::path::Path;
use std::ptr::NonNull;
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AllocAnyThread, MainThreadMarker};
use objc2_av_foundation::{
    AVMediaTypeVideo, AVPlayer, AVPlayerItem, AVPlayerItemVideoOutput, AVURLAsset,
    AVVideoComposition,
};
use objc2_core_foundation::{CFRetained, CFString};
use objc2_core_media::{CMTime, kCMTimeZero};
use objc2_core_video::{
    CVPixelBuffer, kCVPixelBufferMetalCompatibilityKey, kCVPixelBufferPixelFormatTypeKey,
    kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSURL};

unsafe extern "C" {
    /// 系统单调时钟（Mach host time），用于换算播放项当前应显示的时间点。
    fn mach_absolute_time() -> u64;
}

/// 新建或拖动进度后继续拉帧的时长：暂停状态下也要等到新画面送达。
const REFRESH_AFTER_CHANGE: Duration = Duration::from_millis(600);

/// 播放到距结尾这么近时再按播放，从头开始。
const END_EPSILON_SECONDS: f64 = 0.05;

/// 一个预览中的视频播放器；丢弃即停止播放并释放解码资源。
pub struct VideoPlayer {
    player: Retained<AVPlayer>,
    item: Retained<AVPlayerItem>,
    output: Retained<AVPlayerItemVideoOutput>,
    /// 最近一次拉到的画面；没有新帧时继续显示它。
    frame: Option<CFRetained<CVPixelBuffer>>,
    /// 在此时刻之前即使暂停也继续拉帧（首帧、拖动进度后）。
    refresh_until: Instant,
}

impl VideoPlayer {
    /// 打开本地视频并按 `muted` 起播（先设静音再 `play`，避免开头漏出一帧声音）；
    /// 不在主线程或路径非法时返回 `None`。
    pub fn new(path: &Path, muted: bool) -> Option<Self> {
        let mtm = MainThreadMarker::new()?;
        let path_str = path.to_str()?;
        let url = NSURL::fileURLWithPath(&NSString::from_str(path_str));
        let asset = unsafe { AVURLAsset::URLAssetWithURL_options(&url, None) };
        let item = unsafe { AVPlayerItem::playerItemWithAsset(&asset, mtm) };

        // 像素缓冲本身不带轨道旋转；有旋转时套一层视频合成，按显示方向输出画面。
        if track_is_rotated(&asset) {
            #[allow(deprecated)]
            let composition =
                unsafe { AVVideoComposition::videoCompositionWithPropertiesOfAsset(&asset) };
            unsafe { item.setVideoComposition(Some(&composition)) };
        }

        let attributes = pixel_buffer_attributes();
        let output = unsafe {
            AVPlayerItemVideoOutput::initWithPixelBufferAttributes(
                AVPlayerItemVideoOutput::alloc(),
                Some(&attributes),
            )
        };
        unsafe { item.addOutput(&output) };

        let player = unsafe { AVPlayer::playerWithPlayerItem(Some(&item), mtm) };
        // 必须在 play() 之前应用静音，否则第一帧音频会漏出来。
        unsafe { player.setMuted(muted) };
        unsafe { player.play() };

        Some(Self {
            player,
            item,
            output,
            frame: None,
            refresh_until: Instant::now() + REFRESH_AFTER_CHANGE,
        })
    }

    /// 开始播放；已播完时从头开始。
    pub fn play(&mut self) {
        let duration = self.duration();
        let at_end = duration > 0.0 && self.position() >= duration - END_EPSILON_SECONDS;
        if at_end {
            self.seek(0.0);
        }
        unsafe { self.player.play() };
    }

    /// 暂停。
    pub fn pause(&mut self) {
        unsafe { self.player.pause() };
    }

    /// 播放/暂停切换。
    pub fn toggle(&mut self) {
        if self.is_playing() {
            self.pause();
        } else {
            self.play();
        }
    }

    /// 是否正在播放（播完后 AVPlayer 会自动把速率置 0）。
    pub fn is_playing(&self) -> bool {
        let rate = unsafe { self.player.rate() };
        rate > 0.0
    }

    /// 精确跳转到指定秒数。
    pub fn seek(&mut self, seconds: f64) {
        let target = seconds.max(0.0);
        let time = unsafe { CMTime::with_seconds(target, 600) };
        let zero = unsafe { kCMTimeZero };
        unsafe {
            self.player
                .seekToTime_toleranceBefore_toleranceAfter(time, zero, zero)
        };
        self.refresh_until = Instant::now() + REFRESH_AFTER_CHANGE;
    }

    /// 设置静音。
    pub fn set_muted(&mut self, muted: bool) {
        unsafe { self.player.setMuted(muted) };
    }

    /// 是否静音。
    pub fn is_muted(&self) -> bool {
        unsafe { self.player.isMuted() }
    }

    /// 当前播放位置，秒。
    pub fn position(&self) -> f64 {
        let seconds = unsafe { self.player.currentTime().seconds() };
        finite_or_zero(seconds)
    }

    /// 总时长，秒；播放项尚未就绪时为 0。
    pub fn duration(&self) -> f64 {
        let seconds = unsafe { self.item.duration().seconds() };
        finite_or_zero(seconds)
    }

    /// 是否需要继续每帧刷新（播放中，或首帧/跳转后等待新画面）。
    pub fn wants_frames(&self) -> bool {
        self.is_playing() || Instant::now() < self.refresh_until
    }

    /// 拉取当前应显示的画面；没有新帧时返回上一帧，尚无画面时返回 `None`。
    pub fn current_frame(&mut self) -> Option<CFRetained<CVPixelBuffer>> {
        let host_time = unsafe { mach_absolute_time() } as i64;
        let item_time = unsafe { self.output.itemTimeForMachAbsoluteTime(host_time) };
        let has_new = unsafe { self.output.hasNewPixelBufferForItemTime(item_time) };
        if has_new {
            let buffer = unsafe {
                self.output
                    .copyPixelBufferForItemTime_itemTimeForDisplay(item_time, std::ptr::null_mut())
            };
            if let Some(buffer) = buffer {
                self.frame = Some(into_cf_retained(buffer));
            }
        }
        self.frame.clone()
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        unsafe {
            self.player.pause();
            self.player.replaceCurrentItemWithPlayerItem(None);
        }
    }
}

/// 输出像素格式：420YpCbCr8BiPlanarFullRange + Metal 兼容（GPUI surface 需要）。
fn pixel_buffer_attributes() -> Retained<NSDictionary<NSString, AnyObject>> {
    let format_key = cf_key(unsafe { kCVPixelBufferPixelFormatTypeKey });
    let metal_key = cf_key(unsafe { kCVPixelBufferMetalCompatibilityKey });
    let format = NSNumber::new_u32(kCVPixelFormatType_420YpCbCr8BiPlanarFullRange);
    let metal = NSNumber::new_bool(true);
    let values: [&AnyObject; 2] = [&format, &metal];
    NSDictionary::from_slices(&[format_key, metal_key], &values)
}

/// CFString 与 NSString 免费桥接，直接按 NSString 引用使用。
fn cf_key(key: &'static CFString) -> &'static NSString {
    unsafe { &*(key as *const CFString).cast::<NSString>() }
}

/// 首条视频轨道是否带非单位的显示变换（手机竖拍等）。
fn track_is_rotated(asset: &AVURLAsset) -> bool {
    let Some(media_type) = (unsafe { AVMediaTypeVideo }) else {
        return false;
    };
    #[allow(deprecated)]
    let tracks = unsafe { asset.tracksWithMediaType(media_type) };
    let Some(track) = tracks.firstObject() else {
        return false;
    };
    let t = unsafe { track.preferredTransform() };
    let is_identity = t.a == 1.0 && t.b == 0.0 && t.c == 0.0 && t.d == 1.0;
    !is_identity
}

/// AVFoundation 返回的 `Retained` 与 GPUI 需要的 `CFRetained` 是同一个 +1 引用，转移所有权即可。
fn into_cf_retained(buffer: Retained<CVPixelBuffer>) -> CFRetained<CVPixelBuffer> {
    let raw = Retained::into_raw(buffer);
    // SAFETY: `into_raw` 返回非空指针，并把一份引用计数的所有权交给 CFRetained。
    unsafe { CFRetained::from_raw(NonNull::new_unchecked(raw)) }
}

fn finite_or_zero(seconds: f64) -> f64 {
    let valid = seconds.is_finite() && seconds > 0.0;
    if valid { seconds } else { 0.0 }
}
