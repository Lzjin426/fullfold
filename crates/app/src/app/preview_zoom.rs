//! 预览缩放/平移的手势落点：空格快看、详情大页、单图灯箱（含 Quiet）共用。
//!
//! 渲染层的事件闭包只负责把 `ScrollEvent` / `PinchEvent` 换算成像素增量后调用
//! 这里；几何上下文（适配倍率、可视区、视口中心）统一由本模块按当前布局计算，
//! 键盘、工具栏按钮与 devtools 验证命令走的是同一条状态路径。

use crate::ui::image_zoom::{ZoomCtx, ZoomView};
use crate::*;

impl AppView {
    // ---------- 几何上下文 ----------

    /// 当前预览层（快看 / 详情，含 Quiet 只读源）的缩放几何；无预览时返回 None。
    pub(crate) fn overlay_zoom_ctx(&self) -> Option<ZoomCtx> {
        let ov = self.modal.overlay.as_ref()?;
        let len = self.preview_len();
        if len == 0 {
            return None;
        }
        let img = self.preview_dims(ov.index.min(len - 1));
        let (card_x, card_y, card_w, card_h) =
            crate::ui::overlay::quicklook_card_rect(self.viewport_w, self.viewport_h);
        if ov.mode == PreviewMode::QuickLook {
            let header_h = 44.0;
            let body_h = (card_h - header_h).max(120.0);
            let max_w = (card_w - 24.0).max(120.0);
            let max_h = (body_h - 24.0).max(100.0);
            Some(ZoomCtx {
                fit: (max_w / img.0).min(max_h / img.1).max(0.001),
                img,
                viewport: (card_w, body_h),
                center: (card_x + card_w * 0.5, card_y + header_h + body_h * 0.5),
            })
        } else {
            let detail_h = self.viewport_h.max(300.0);
            let canvas_h = (detail_h - 52.0 - 76.0).max(120.0);
            let canvas_w = (self.collection.content_w - 1.0).max(240.0);
            let max_w = (canvas_w - 112.0).max(120.0);
            let max_h = (canvas_h - 72.0).max(100.0);
            let sidebar_w = self.chrome.sidebar_spring.value.max(0.0);
            Some(ZoomCtx {
                fit: (max_w / img.0).min(max_h / img.1).max(0.001),
                img,
                viewport: (canvas_w, canvas_h),
                center: (sidebar_w + canvas_w * 0.5, 52.0 + canvas_h * 0.5),
            })
        }
    }

    /// 单图灯箱（阅读器图片 / Quiet 图库图片）的缩放几何。
    pub(crate) fn image_preview_zoom_ctx(&self) -> Option<ZoomCtx> {
        let st = self.modal.image_preview.as_ref()?;
        let (card_x, card_y, card_w, card_h) =
            crate::ui::overlay::quicklook_card_rect(self.viewport_w, self.viewport_h);
        let header_h = 44.0;
        let body_h = (card_h - header_h).max(120.0);
        let max_w = (card_w - 24.0).max(120.0);
        let max_h = (body_h - 24.0).max(100.0);
        let (img, fit) = match st.img_size {
            Some((w, h)) if w >= 1.0 && h >= 1.0 => {
                ((w, h), (max_w / w).min(max_h / h).max(0.001))
            }
            // SVG 等解不出像素尺寸：按适配框等比展示，zoom 相对适配比例。
            _ => ((max_w, max_h), 1.0),
        };
        Some(ZoomCtx {
            fit,
            img,
            viewport: (card_w, body_h),
            center: (card_x + card_w * 0.5, card_y + header_h + body_h * 0.5),
        })
    }

    // ---------- 状态投影 ----------

    fn overlay_zoom_view(&self) -> Option<ZoomView> {
        let ov = self.modal.overlay.as_ref()?;
        Some(ZoomView::new(
            ov.zoom,
            ov.actual,
            (ov.pan.x.as_f32(), ov.pan.y.as_f32()),
        ))
    }

    fn store_overlay_zoom(&mut self, view: ZoomView) {
        if let Some(ov) = &mut self.modal.overlay {
            ov.zoom = view.zoom;
            ov.actual = view.actual;
            ov.pan = point(px(view.pan_x), px(view.pan_y));
        }
    }

    fn image_preview_view(&self) -> Option<ZoomView> {
        let st = self.modal.image_preview.as_ref()?;
        let has_size = st
            .img_size
            .map(|(w, h)| w >= 1.0 && h >= 1.0)
            .unwrap_or(false);
        Some(ZoomView::new(
            st.zoom,
            st.actual && has_size,
            (st.pan.x.as_f32(), st.pan.y.as_f32()),
        ))
    }

    fn store_image_preview_zoom(&mut self, view: ZoomView) {
        if let Some(st) = &mut self.modal.image_preview {
            st.zoom = view.zoom;
            st.actual = view.actual;
            st.pan = point(px(view.pan_x), px(view.pan_y));
        }
    }

    fn mutate_overlay_zoom(&mut self, f: impl FnOnce(&ZoomCtx, &mut ZoomView)) {
        let (Some(ctx), Some(mut view)) = (self.overlay_zoom_ctx(), self.overlay_zoom_view())
        else {
            return;
        };
        f(&ctx, &mut view);
        self.store_overlay_zoom(view);
    }

    fn mutate_image_preview_zoom(&mut self, f: impl FnOnce(&ZoomCtx, &mut ZoomView)) {
        let (Some(ctx), Some(mut view)) =
            (self.image_preview_zoom_ctx(), self.image_preview_view())
        else {
            return;
        };
        f(&ctx, &mut view);
        self.store_image_preview_zoom(view);
    }

    // ---------- 事件落点：快看 / 详情 ----------

    /// 滚轮/双指滑动。`zoom_modifier` = Cmd/Ctrl 按住。
    pub(crate) fn overlay_scroll(
        &mut self,
        delta_px: (f32, f32),
        pointer: (f32, f32),
        zoom_modifier: bool,
    ) {
        self.mutate_overlay_zoom(|ctx, view| view.scroll(ctx, delta_px, pointer, zoom_modifier));
    }

    /// 触控板双指捏合（macOS `magnifyWithEvent:`）。
    pub(crate) fn overlay_pinch(&mut self, delta: f32, pointer: (f32, f32)) {
        self.mutate_overlay_zoom(|ctx, view| view.pinch(ctx, delta, pointer));
    }

    /// 鼠标拖拽平移（位移已换算为窗口像素）。
    pub(crate) fn overlay_pan_drag(&mut self, delta: (f32, f32)) {
        self.mutate_overlay_zoom(|ctx, view| view.pan_by(ctx, delta));
    }

    /// 工具栏 +/- 与 `+`/`-` 快捷键。
    pub(crate) fn overlay_zoom_step(&mut self, zoom_in: bool) {
        self.mutate_overlay_zoom(|ctx, view| view.zoom_step(ctx, zoom_in));
    }

    /// 双击：适应 ↔ 2× 切换。
    pub(crate) fn overlay_double_click(&mut self) {
        self.mutate_overlay_zoom(|_, view| view.double_click());
    }

    /// 倍率胶囊 / 裸 `0`：回适应窗口并居中。
    pub(crate) fn overlay_reset_fit(&mut self) {
        self.mutate_overlay_zoom(|_, view| view.reset_fit());
    }

    // ---------- 事件落点：单图灯箱（阅读器 / Quiet） ----------

    pub(crate) fn image_preview_scroll(
        &mut self,
        delta_px: (f32, f32),
        pointer: (f32, f32),
        zoom_modifier: bool,
    ) {
        self.mutate_image_preview_zoom(|ctx, view| {
            view.scroll(ctx, delta_px, pointer, zoom_modifier)
        });
    }

    pub(crate) fn image_preview_pinch(&mut self, delta: f32, pointer: (f32, f32)) {
        self.mutate_image_preview_zoom(|ctx, view| view.pinch(ctx, delta, pointer));
    }

    pub(crate) fn image_preview_pan_drag(&mut self, delta: (f32, f32)) {
        self.mutate_image_preview_zoom(|ctx, view| view.pan_by(ctx, delta));
    }

    pub(crate) fn image_preview_zoom_step(&mut self, zoom_in: bool) {
        self.mutate_image_preview_zoom(|ctx, view| view.zoom_step(ctx, zoom_in));
    }

    pub(crate) fn image_preview_double_click(&mut self) {
        self.mutate_image_preview_zoom(|_, view| view.double_click());
    }

    pub(crate) fn image_preview_reset_fit(&mut self) {
        self.mutate_image_preview_zoom(|_, view| view.reset_fit());
    }

    pub(crate) fn image_preview_toggle_actual(&mut self) {
        self.mutate_image_preview_zoom(|_, view| view.toggle_actual());
    }

    // ---------- devtools 验证命令 ----------

    /// 对当前打开着的预览层执行缩放动作，供隔离库 E2E 读取状态文件核验。
    /// 快看/详情优先；否则落到单图灯箱。返回是否有预览层接到这条命令。
    #[cfg(feature = "devtools")]
    pub(crate) fn apply_zoom_command(&mut self, key: &str, value: &str) -> bool {
        if self.modal.overlay.is_none() && self.modal.image_preview.is_none() {
            return false;
        }
        let overlay = self.modal.overlay.is_some();
        let wheel = |app: &mut Self, dy: f32, zoom_modifier: bool| {
            if overlay {
                if let Some(ctx) = app.overlay_zoom_ctx() {
                    app.overlay_scroll((0.0, dy), ctx.center, zoom_modifier);
                }
            } else if let Some(ctx) = app.image_preview_zoom_ctx() {
                app.image_preview_scroll((0.0, dy), ctx.center, zoom_modifier);
            }
        };
        let pinch = |app: &mut Self, delta: f32| {
            if overlay {
                if let Some(ctx) = app.overlay_zoom_ctx() {
                    app.overlay_pinch(delta, ctx.center);
                }
            } else if let Some(ctx) = app.image_preview_zoom_ctx() {
                app.image_preview_pinch(delta, ctx.center);
            }
        };
        match key {
            "zoom" => match value.to_ascii_lowercase().as_str() {
                "in" => {
                    if overlay {
                        self.overlay_zoom_step(true);
                    } else {
                        self.image_preview_zoom_step(true);
                    }
                }
                "out" => {
                    if overlay {
                        self.overlay_zoom_step(false);
                    } else {
                        self.image_preview_zoom_step(false);
                    }
                }
                "reset" => {
                    if overlay {
                        self.overlay_reset_fit();
                    } else {
                        self.image_preview_reset_fit();
                    }
                }
                "double" => {
                    if overlay {
                        self.overlay_double_click();
                    } else {
                        self.image_preview_double_click();
                    }
                }
                "fit" => {
                    if overlay {
                        self.toggle_preview_actual();
                    } else {
                        self.image_preview_toggle_actual();
                    }
                }
                _ => return false,
            },
            "wheel" => {
                let raw = value.trim();
                // `wheel=<dy>` = 普通双指滑动；`wheel=<dy>:zoom` 模拟 Cmd/Ctrl+滑动。
                let (dy_text, zoom_modifier) = match raw.rsplit_once(':') {
                    Some((dy, "zoom")) => (dy, true),
                    _ => (raw, false),
                };
                let Ok(dy) = dy_text.parse::<f32>() else {
                    return false;
                };
                if !dy.is_finite() {
                    return false;
                }
                wheel(self, dy, zoom_modifier);
            }
            "pinch" => {
                let Ok(delta) = value.trim().parse::<f32>() else {
                    return false;
                };
                if !delta.is_finite() {
                    return false;
                }
                pinch(self, delta);
            }
            _ => return false,
        }
        true
    }
}
