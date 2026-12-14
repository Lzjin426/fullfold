//! 图片预览（空格快看 / 详情大页 / Quiet 灯箱）共用的缩放与平移几何。
//!
//! 三处预览的布局各不相同，但手势契约完全一致：
//! - 双指捏合、Cmd/Ctrl + 滚轮：以指针为中心缩放；
//! - 图片未溢出视口（「适应窗口」100%）：双指滑动同样走缩放；
//! - 图片已溢出视口（>100%）：双指滑动 = 平移，并做边缘钳制；
//! - 双击在「适应窗口」与 2× 之间切换；
//! - 缩放下限 25%、上限 400%，平移永远不允许把图片整块拖出视口。

pub(crate) const ZOOM_MIN: f32 = 0.25;
pub(crate) const ZOOM_MAX: f32 = 4.0;
/// 双击放大目标：相对当前模式的基准倍率（适应 → 适应×2，1:1 → 200%）。
pub(crate) const DOUBLE_CLICK_ZOOM: f32 = 2.0;
/// 滚轮一格（约 40px 像素增量）≈ 8% 倍率，沿用旧手感。
const WHEEL_LINE_PX: f32 = 40.0;
const WHEEL_ZOOM_PER_LINE: f32 = 0.08;
/// 工具栏 +/- 与快捷键步进。
const ZOOM_STEP_IN: f32 = 1.1;
const ZOOM_STEP_OUT: f32 = 0.9;
/// 双击切换判定的死区：距离 1× 不足 15% 都视为「基准态」。
const DOUBLE_CLICK_EPSILON: f32 = 0.15;

/// 一次预览的缩放状态（三处预览各自字段的投影，便于纯函数测试）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ZoomView {
    pub zoom: f32,
    pub actual: bool,
    pub pan_x: f32,
    pub pan_y: f32,
}

impl ZoomView {
    pub(crate) fn new(zoom: f32, actual: bool, pan: (f32, f32)) -> Self {
        Self {
            zoom,
            actual,
            pan_x: pan.0,
            pan_y: pan.1,
        }
    }
}

/// 预览面的几何上下文：适配倍率、图片原始尺寸、可视区尺寸与视口中心。
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ZoomCtx {
    /// 「适应窗口」模式下的基准倍率。
    pub fit: f32,
    /// 图片原始尺寸（调用方已做 1px 下限保护）。
    pub img: (f32, f32),
    /// 图片可视区尺寸（快看正文区 / 详情画布 / 单图灯箱正文区）。
    pub viewport: (f32, f32),
    /// 视口中心（窗口坐标），把指针位置换算成相对中心的偏移。
    pub center: (f32, f32),
}

impl ZoomCtx {
    /// 当前模式下的实际渲染倍率。
    pub(crate) fn scale(&self, view: ZoomView) -> f32 {
        self.scale_for_zoom(view, view.zoom)
    }

    /// 指定 zoom 对应的渲染倍率；`actual`（1:1）模式不以适配倍率为基准。
    pub(crate) fn scale_for_zoom(&self, view: ZoomView, zoom: f32) -> f32 {
        if view.actual {
            zoom
        } else {
            (self.fit * zoom).max(0.001)
        }
    }

    /// 图片渲染块尺寸，与渲染层的 40px 下限保持一致。
    pub(crate) fn content(&self, view: ZoomView) -> (f32, f32) {
        let scale = self.scale(view);
        ((self.img.0 * scale).max(40.0), (self.img.1 * scale).max(40.0))
    }

    /// 图片是否已溢出视口；只有溢出时才允许平移。
    pub(crate) fn can_pan(&self, view: ZoomView) -> bool {
        let (w, h) = self.content(view);
        w > self.viewport.0 + 0.5 || h > self.viewport.1 + 0.5
    }

    /// 指针相对视口中心的偏移。
    pub(crate) fn pointer_offset(&self, pointer: (f32, f32)) -> (f32, f32) {
        (pointer.0 - self.center.0, pointer.1 - self.center.1)
    }

    /// 平移边界钳制：不足视口的轴居中归零，溢出的轴限制在图片边缘内。
    pub(crate) fn clamp_pan(&self, view: ZoomView, pan: (f32, f32)) -> (f32, f32) {
        let (w, h) = self.content(view);
        (
            clamp_axis(pan.0, w, self.viewport.0),
            clamp_axis(pan.1, h, self.viewport.1),
        )
    }
}

fn clamp_axis(pan: f32, content: f32, viewport: f32) -> f32 {
    let limit = ((content - viewport) * 0.5).max(0.0);
    pan.clamp(-limit, limit)
}

pub(crate) fn clamp_zoom(zoom: f32) -> f32 {
    if zoom.is_finite() {
        zoom.clamp(ZOOM_MIN, ZOOM_MAX)
    } else {
        1.0
    }
}

/// 滚轮/双指滑动的缩放因子（dy 为屏幕像素增量，正方向 = 放大）。
pub(crate) fn wheel_zoom_factor(dy_px: f32) -> f32 {
    if dy_px.is_finite() {
        (1.0 + (dy_px / WHEEL_LINE_PX) * WHEEL_ZOOM_PER_LINE).max(0.05)
    } else {
        1.0
    }
}

/// 触控板捏合的缩放因子（delta 为 macOS magnification 增量，0.1 = 放大 10%）。
pub(crate) fn pinch_zoom_factor(delta: f32) -> f32 {
    if delta.is_finite() {
        (1.0 + delta).clamp(0.05, 20.0)
    } else {
        1.0
    }
}

impl ZoomView {
    /// 以 `pointer` 为锚点缩放：指针下的图像内容保持不动，结果含边界钳制。
    pub(crate) fn zoom_about(&mut self, ctx: &ZoomCtx, factor: f32, pointer: (f32, f32)) {
        let old_scale = ctx.scale(*self);
        let new_zoom = clamp_zoom(self.zoom * factor);
        let new_scale = ctx.scale_for_zoom(*self, new_zoom);
        let offset = ctx.pointer_offset(pointer);
        let k = if old_scale > f32::EPSILON {
            new_scale / old_scale
        } else {
            1.0
        };
        // 图像内容 u 在屏幕上的位置 = pan + u*scale；令缩放前后指针下的 u 不动，
        // 解出 pan' = offset - (offset - pan) * (scale'/scale)。
        self.zoom = new_zoom;
        let pan = (
            offset.0 - (offset.0 - self.pan_x) * k,
            offset.1 - (offset.1 - self.pan_y) * k,
        );
        let (x, y) = ctx.clamp_pan(*self, pan);
        self.pan_x = x;
        self.pan_y = y;
    }

    /// 滚轮/双指滑动：Cmd/Ctrl 按住总是缩放；否则已放大平移、未放大缩放。
    pub(crate) fn scroll(
        &mut self,
        ctx: &ZoomCtx,
        delta_px: (f32, f32),
        pointer: (f32, f32),
        zoom_modifier: bool,
    ) {
        if !zoom_modifier && ctx.can_pan(*self) {
            self.pan_by(ctx, delta_px);
        } else {
            self.zoom_about(ctx, wheel_zoom_factor(delta_px.1), pointer);
        }
    }

    /// 双指捏合：以捏合中心为锚点缩放。
    pub(crate) fn pinch(&mut self, ctx: &ZoomCtx, delta: f32, pointer: (f32, f32)) {
        self.zoom_about(ctx, pinch_zoom_factor(delta), pointer);
    }

    /// 平移并钳制（双指滑动与鼠标拖拽共用）。
    pub(crate) fn pan_by(&mut self, ctx: &ZoomCtx, delta: (f32, f32)) {
        let (x, y) = ctx.clamp_pan(*self, (self.pan_x + delta.0, self.pan_y + delta.1));
        self.pan_x = x;
        self.pan_y = y;
    }

    /// +/- 步进缩放，视口中心锚定。
    pub(crate) fn zoom_step(&mut self, ctx: &ZoomCtx, zoom_in: bool) {
        let factor = if zoom_in { ZOOM_STEP_IN } else { ZOOM_STEP_OUT };
        self.zoom_about(ctx, factor, ctx.center);
    }

    /// 双击：适应（1×）与 2× 之间切换并归位居中。
    pub(crate) fn double_click(&mut self) {
        self.zoom = if (self.zoom - 1.0).abs() < DOUBLE_CLICK_EPSILON {
            DOUBLE_CLICK_ZOOM
        } else {
            1.0
        };
        self.actual = false;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
    }

    /// 回到「适应窗口」基准倍率并居中（倍率胶囊 / 裸 0）。
    pub(crate) fn reset_fit(&mut self) {
        self.zoom = 1.0;
        self.actual = false;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
    }

    /// 「适应窗口」↔「1:1」切换并居中（Cmd+0 / 适应按钮）。
    pub(crate) fn toggle_actual(&mut self) {
        self.actual = !self.actual;
        self.zoom = 1.0;
        self.pan_x = 0.0;
        self.pan_y = 0.0;
    }
}

#[cfg(test)]
#[path = "../../tests/unit/ui_image_zoom_tests.rs"]
mod tests;
