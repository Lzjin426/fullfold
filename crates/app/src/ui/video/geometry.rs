//! 全比例视频容器几何计算（16:9 / 9:16 竖屏 / 21:9 超宽 / 4:3 / 1:1）。
//!
//! 所有尺寸都在**物理像素**上按原始宽高比取整，再换算回逻辑像素：GPUI 容器与原生
//! WebView 共用同一组物理边界，不再出现「宽高各自按逻辑点四舍五入」留下的半像素深色条。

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

fn safe_scale(scale: f32) -> f32 {
    if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    }
}

/// 在可用区域内按真实比例求逻辑 `(width, height)`，物理像素取整。
///
/// 先固定受限轴为整数物理像素，再由原始比例推导另一轴并四舍五入到最近物理像素；
/// 不再分别对逻辑宽高取整，因此不会人为制造 0.5pt 比例误差。
fn fit_logical_size(ratio: f32, avail_w: f32, avail_h: f32, scale: f32) -> (f32, f32) {
    let scale = safe_scale(scale);
    let avail_w_px = (avail_w.max(0.0) * scale).floor().max(1.0);
    let avail_h_px = (avail_h.max(0.0) * scale).floor().max(1.0);
    let (w_px, h_px) = if avail_w_px / avail_h_px >= ratio {
        let h_px = avail_h_px.round().max(1.0);
        let w_px = (h_px * ratio).round().clamp(1.0, avail_w_px);
        (w_px, h_px)
    } else {
        let w_px = avail_w_px.round().max(1.0);
        let h_px = (w_px / ratio).round().clamp(1.0, avail_h_px);
        (w_px, h_px)
    };
    (w_px / scale, h_px / scale)
}

/// 正文原位视频块精确 `(width, height)`：
/// - 16:9 / 21:9 横屏：尽量贴满正文列宽，按真实比例算高度；
/// - 9:16 竖屏：限制合理一屏最大高度，并按真实比例收缩宽度居中展示。
pub(crate) fn inline_video_box(
    width: u32,
    height: u32,
    content_w: f32,
    viewport_h: f32,
    scroll_h: Option<f32>,
    scale: f32,
) -> (f32, f32) {
    let max_w = content_w.max(160.0);
    let mut max_h = (viewport_h - 140.0).clamp(240.0, 560.0);
    if let Some(sh) = scroll_h.filter(|v| v.is_finite() && *v > 220.0) {
        max_h = max_h.min((sh - 24.0).max(200.0));
    }
    let ratio = effective_aspect_ratio(width, height);
    let min_w = 120.0_f32.min(max_w);
    let min_h = 120.0_f32.min(max_h);
    let (w, h) = fit_logical_size(ratio, max_w, max_h, scale);
    // 极端比例、极小窗口下保住可点击面积；最小尺寸本身也吸附到物理像素。
    let scale = safe_scale(scale);
    let w_px = ((w * scale).round().max((min_w * scale).ceil())).min((max_w * scale).floor().max(1.0));
    let h_px = ((h * scale).round().max((min_h * scale).ceil())).min((max_h * scale).floor().max(1.0));
    (w_px / scale, h_px / scale)
}

/// 预览层 / 灯箱显式可用区内的精确 `(width, height)`（物理像素对齐，保持原始比例）。
pub(crate) fn fit_video_box(
    width: u32,
    height: u32,
    avail_w: f32,
    avail_h: f32,
    scale: f32,
) -> (f32, f32) {
    let avail_w = avail_w.max(40.0);
    let avail_h = avail_h.max(40.0);
    let ratio = effective_aspect_ratio(width, height);
    let scale = safe_scale(scale);
    let (w, h) = fit_logical_size(ratio, avail_w, avail_h, scale);
    let w_px = (w * scale).round().clamp(1.0, (avail_w * scale).floor().max(1.0));
    let h_px = (h * scale).round().clamp(1.0, (avail_h * scale).floor().max(1.0));
    (w_px / scale, h_px / scale)
}

/// 居中放大灯箱的精确 `(width, height)`：在视口安全边距内严格贴合视频原始比例。
pub(crate) fn lightbox_video_box(
    width: u32,
    height: u32,
    viewport_w: f32,
    viewport_h: f32,
    scale: f32,
) -> (f32, f32) {
    let avail_w = (viewport_w * 0.90).clamp(240.0, 1200.0);
    let avail_h = (viewport_h - 96.0).clamp(180.0, 860.0);
    fit_video_box(width, height, avail_w, avail_h, scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_rounding_preserves_aspect_ratio_on_histogram_resolutions() {
        // 2x 屏：1920x1080 在 680 逻辑宽下高度恰好是 382.5 逻辑点（765 物理像素）。
        let (w, h) = inline_video_box(1920, 1080, 680.0, 800.0, None, 2.0);
        assert_eq!((w, h), (680.0, 382.5));
        // 1x 屏：只能落在整数物理像素，仍不得超宽/超高。
        let (w1, h1) = inline_video_box(1920, 1080, 680.0, 800.0, None, 1.0);
        assert_eq!(w1, 680.0);
        assert!(h1 == 382.0 || h1 == 383.0);
        // 竖屏与超宽屏保持原比例。
        let (pw, ph) = inline_video_box(720, 1280, 680.0, 800.0, None, 2.0);
        assert_eq!((pw, ph), (315.0, 560.0));
        let (uw, uh) = inline_video_box(2560, 1080, 680.0, 800.0, None, 2.0);
        assert_eq!((uw, uh), (680.0, 287.0));
    }

    #[test]
    fn fit_box_never_exceeds_available_area_and_snaps_to_device_pixels() {
        for scale in [1.0_f32, 1.25, 1.5, 2.0] {
            let (w, h) = fit_video_box(1920, 1080, 680.3, 500.2, scale);
            assert!(w <= 680.3 + 1e-3, "w={w} scale={scale}");
            assert!(h <= 500.2 + 1e-3, "h={h} scale={scale}");
            let wpx = w * scale;
            let hpx = h * scale;
            assert!((wpx - wpx.round()).abs() < 1e-3);
            assert!((hpx - hpx.round()).abs() < 1e-3);
        }
    }
}
