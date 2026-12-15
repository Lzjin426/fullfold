//! 全比例零黑边视频容器几何计算（16:9 / 9:16 竖屏 / 21:9 超宽 / 4:3 / 1:1）。
//!
//! 所有计算均为纯函数，确保正文原位播放器、放大灯箱与悬浮小窗在任意比例下
//! 容器尺寸严格贴合视频原始比例，彻底消灭上下或左右大黑边。

use std::path::Path;

/// 默认回退比例（16:9）。
pub(crate) const DEFAULT_ASPECT_RATIO: f32 = 16.0 / 9.0;

/// 合法比例钳制下界（防止损坏元数据撑出极端细条）。
const MIN_ASPECT_RATIO: f32 = 0.35;
/// 合法比例钳制上界。
const MAX_ASPECT_RATIO: f32 = 3.5;

/// 计算有效宽高比（缺省或非法时回退 16:9，极端值安全钳制）。
pub(crate) fn effective_aspect_ratio(width: u32, height: u32) -> f32 {
    if width == 0 || height == 0 {
        return DEFAULT_ASPECT_RATIO;
    }
    let ratio = width as f32 / height as f32;
    if !ratio.is_finite() || ratio <= 0.0 {
        return DEFAULT_ASPECT_RATIO;
    }
    ratio.clamp(MIN_ASPECT_RATIO, MAX_ASPECT_RATIO)
}

/// 面向播放器轻角标的比例短标签（16:9 / 9:16 / 21:9 / 4:3 / 1:1）。
pub(crate) fn aspect_label(width: u32, height: u32) -> &'static str {
    let r = effective_aspect_ratio(width, height);
    if (r - 16.0 / 9.0).abs() <= 0.14 {
        "16:9"
    } else if (r - 9.0 / 16.0).abs() <= 0.08 {
        "9:16"
    } else if r >= 2.15 {
        "21:9"
    } else if (r - 1.0).abs() <= 0.08 {
        "1:1"
    } else if (r - 4.0 / 3.0).abs() <= 0.10 {
        "4:3"
    } else if (r - 3.0 / 4.0).abs() <= 0.08 {
        "3:4"
    } else if r < 1.0 {
        "竖屏"
    } else {
        "宽屏"
    }
}

/// 从本地封面图文件头轻探测像素宽高（供元数据缺 `width/height` 时零黑边兜底）。
pub(crate) fn probe_poster_dimensions(path: &Path) -> Option<(u32, u32)> {
    image::image_dimensions(path)
        .ok()
        .filter(|(w, h)| *w > 0 && *h > 0)
}

/// 正文原位视频块精确 `(width, height)`：
/// - 16:9 / 21:9 横屏：尽量贴满正文列宽，按真实比例算高度，上下零黑边；
/// - 9:16 竖屏：限制合理一屏最大高度，并按真实比例收缩宽度居中展示，左右零黑边且不撑爆屏幕。
pub(crate) fn inline_video_box(
    width: u32,
    height: u32,
    content_w: f32,
    viewport_h: f32,
    scroll_h: Option<f32>,
) -> (f32, f32) {
    let max_w = content_w.max(160.0);
    let mut max_h = (viewport_h - 140.0).clamp(240.0, 560.0);
    if let Some(sh) = scroll_h.filter(|v| v.is_finite() && *v > 220.0) {
        max_h = max_h.min((sh - 24.0).max(200.0));
    }
    let ratio = effective_aspect_ratio(width, height);
    let natural_h = max_w / ratio;
    if natural_h <= max_h {
        let h = natural_h.clamp(120.0, max_h).round();
        let w = (h * ratio).min(max_w).round().max(120.0);
        (w, h)
    } else {
        let h = max_h.round();
        let w = (h * ratio).clamp(160.0, max_w).round();
        (w, h)
    }
}

/// 居中放大灯箱的精确 `(width, height)`：在视口安全边距内严格贴合视频原始比例（零黑边）。
pub(crate) fn lightbox_video_box(
    width: u32,
    height: u32,
    viewport_w: f32,
    viewport_h: f32,
) -> (f32, f32) {
    let avail_w = (viewport_w - 96.0).clamp(240.0, 1280.0);
    let avail_h = (viewport_h - 96.0).clamp(180.0, 860.0);
    let ratio = effective_aspect_ratio(width, height);
    if avail_w / avail_h >= ratio {
        let h = avail_h.round();
        let w = (h * ratio).round().clamp(160.0, avail_w);
        (w, h)
    } else {
        let w = avail_w.round();
        let h = (w / ratio).round().clamp(120.0, avail_h);
        (w, h)
    }
}

/// 独立置顶悬浮小窗（PiP）的等比 `(width, height)`：
/// 始终严格按原始宽高比缩放，竖屏视频额外限高避免撑满屏幕。
pub(crate) fn pip_video_box(width: u32, height: u32, target_w: f32) -> (f32, f32) {
    let ratio = effective_aspect_ratio(width, height);
    let min_w = if ratio < 1.0 { 180.0 } else { 220.0 };
    let max_w = if ratio < 1.0 { 340.0 } else { 640.0 };
    let max_h = if ratio < 1.0 { 480.0 } else { 420.0 };
    let min_h = 110.0_f32;

    let mut w = target_w.clamp(min_w, max_w);
    let mut h = w / ratio;
    if h > max_h {
        h = max_h;
        w = (h * ratio).clamp(min_w, max_w);
    } else if h < min_h {
        h = min_h;
        w = (h * ratio).clamp(min_w, max_w);
    }
    (w.round(), h.round())
}
