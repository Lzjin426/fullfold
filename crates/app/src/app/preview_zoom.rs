//! 预览缩放/平移的手势落点：空格快看、详情大页、单图灯箱（含 Quiet）共用。
//!
//! 状态机在 `ui::image_viewer::state`，画布原语在 `ui::image_viewer::canvas`；
//! 本模块只做「路由 + 实测视口几何 + 事件落点」，键盘、工具栏与 devtools
//! 验证命令走同一条状态路径。

use std::cell::Cell;
use std::rc::Rc;

use crate::ui::image_viewer::{
    zoom_label, ImageViewerState, ScrollEnv, ScrollOutcome, ViewerRect, ViewerSurface,
    ViewerViewport,
};
use crate::*;

impl AppView {
    // ---------- 状态访问 ----------

    fn viewer_ref(&self, surface: ViewerSurface) -> Option<&ImageViewerState> {
        match surface {
            ViewerSurface::Overlay => self.modal.overlay.as_ref().map(|ov| &ov.viewer),
            ViewerSurface::ImagePreview => {
                self.modal.image_preview.as_ref().map(|st| &st.viewer)
            }
        }
    }

    fn viewer_mut(&mut self, surface: ViewerSurface) -> Option<&mut ImageViewerState> {
        match surface {
            ViewerSurface::Overlay => self.modal.overlay.as_mut().map(|ov| &mut ov.viewer),
            ViewerSurface::ImagePreview => {
                self.modal.image_preview.as_mut().map(|st| &mut st.viewer)
            }
        }
    }

    pub(crate) fn viewer_bounds_slot(&self, surface: ViewerSurface) -> Rc<Cell<Option<ViewerRect>>> {
        match surface {
            ViewerSurface::Overlay => self
                .modal
                .overlay
                .as_ref()
                .map(|ov| ov.viewer.bounds.clone())
                .unwrap_or_else(|| Rc::new(Cell::new(None))),
            ViewerSurface::ImagePreview => self
                .modal
                .image_preview
                .as_ref()
                .map(|st| st.viewer.bounds.clone())
                .unwrap_or_else(|| Rc::new(Cell::new(None))),
        }
    }

    /// 快看/灯箱卡片正文区的「首帧未测量前」兜底矩形；实测 bounds 一旦回写立即优先。
    fn lightbox_body_rect(&self) -> ViewerRect {
        let (card_x, card_y, card_w, card_h) =
            crate::ui::overlay::quicklook_card_rect(self.viewport_w, self.viewport_h);
        let header_h = 44.0;
        let body_h = (card_h - header_h).max(120.0);
        ViewerRect::new(card_x, card_y + header_h, card_w, body_h)
    }

    /// 详情画布未测量前的兜底矩形（首帧后由 canvas 探针回写真实 bounds）。
    fn detail_canvas_rect(&self) -> ViewerRect {
        let detail_h = self.viewport_h.max(300.0);
        let top = if self.icloud_detail_header_active() {
            crate::ui::detail_view::ICLOUD_DETAIL_BAR_H
        } else {
            0.0
        };
        let canvas_h = (detail_h - top - 76.0).max(120.0);
        let canvas_w = self.collection.content_w.max(240.0);
        let sidebar_w = self.chrome.sidebar_spring.value.max(0.0);
        ViewerRect::new(sidebar_w, top, canvas_w, canvas_h)
    }

    /// 当前查看器视口的精确几何（优先使用 canvas 实测 bounds）。
    pub(crate) fn viewer_viewport(&self, surface: ViewerSurface) -> Option<ViewerViewport> {
        match surface {
            ViewerSurface::Overlay => {
                let ov = self.modal.overlay.as_ref()?;
                let len = self.preview_len();
                if len == 0 {
                    return None;
                }
                let dims = self.preview_dims(ov.index.min(len - 1));
                let is_video = self.preview_media_is_video(ov.index.min(len - 1));
                let rect = ov.viewer.bounds.get().unwrap_or_else(|| {
                    if ov.mode == PreviewMode::QuickLook {
                        if is_video {
                            let r = crate::ui::preview_fx::quicklook_stage_rect(
                                self.viewport_w,
                                self.viewport_h,
                            );
                            ViewerRect::new(r.x, r.y, r.w, r.h)
                        } else {
                            // 图片快看铺满整窗：图片以整窗为中心，适应倍率只预留工具栏边距。
                            ViewerRect::new(0.0, 0.0, self.viewport_w, self.viewport_h)
                        }
                    } else {
                        self.detail_canvas_rect()
                    }
                });
                let vp = ViewerViewport::new(rect, Some(dims));
                let vp = if !is_video && ov.mode == PreviewMode::QuickLook {
                    vp.with_fit_inset(
                        crate::ui::overlay::QUICKLOOK_IMAGE_FIT_PAD_X,
                        crate::ui::overlay::QUICKLOOK_IMAGE_FIT_PAD_Y,
                    )
                } else if !is_video && ov.mode == PreviewMode::Detail {
                    vp.with_fit_inset(
                        crate::ui::overlay::DETAIL_IMAGE_FIT_PAD_X,
                        crate::ui::overlay::DETAIL_IMAGE_FIT_PAD_Y,
                    )
                } else {
                    vp
                };
                Some(vp)
            }
            ViewerSurface::ImagePreview => {
                let st = self.modal.image_preview.as_ref()?;
                let rect = st
                    .viewer
                    .bounds
                    .get()
                    .unwrap_or_else(|| self.lightbox_body_rect());
                Some(ViewerViewport::new(rect, st.img_size))
            }
        }
    }

    /// 渲染用倍率：首帧尚未同步时按适应基准兜底。
    pub(crate) fn viewer_scale(&self, surface: ViewerSurface, vp: &ViewerViewport) -> f32 {
        match self.viewer_ref(surface) {
            Some(viewer) if viewer.scale.is_finite() && viewer.scale > 0.0 => viewer.scale,
            _ => vp.base_scale(),
        }
    }

    pub(crate) fn viewer_pan(&self, surface: ViewerSurface) -> (f32, f32) {
        self.viewer_ref(surface).map(|v| v.pan).unwrap_or((0.0, 0.0))
    }

    pub(crate) fn viewer_dragging(&self, surface: ViewerSurface) -> bool {
        self.viewer_ref(surface).is_some_and(|v| v.drag.is_some())
    }

    /// 透明图预览当前生效的棋盘格方案（默认跟随主题；当前查看会话反色后取反）。
    pub(crate) fn viewer_checkerboard_dark(
        &self,
        surface: ViewerSurface,
        theme_is_dark: bool,
    ) -> bool {
        self.viewer_ref(surface)
            .map(|viewer| viewer.checkerboard_is_dark(theme_is_dark))
            .unwrap_or(theme_is_dark)
    }

    /// canvas 探针回写实测 bounds 后调用：重新钳制 pan 并保持适应态同步。
    pub(crate) fn sync_viewer_viewport(&mut self, surface: ViewerSurface) -> bool {
        let Some(vp) = self.viewer_viewport(surface) else {
            return false;
        };
        let Some(viewer) = self.viewer_mut(surface) else {
            return false;
        };
        let before_scale = viewer.scale;
        let before_pan = viewer.pan;
        let had_drag = viewer.drag.is_some();
        viewer.sync_viewport(&vp);
        viewer.scale != before_scale
            || viewer.pan != before_pan
            || (had_drag && viewer.drag.is_none())
    }

    // ---------- 统一事件落点 ----------

    fn apply_viewer_scroll(&mut self, surface: ViewerSurface, ev: &ScrollEvent) -> Option<isize> {
        let vp = self.viewer_viewport(surface)?;
        let allow_swipe = surface == ViewerSurface::Overlay;
        let viewer = self.viewer_mut(surface)?;
        match viewer.handle_scroll(&vp, ev, Instant::now(), ScrollEnv::current(), allow_swipe) {
            ScrollOutcome::Navigate(delta) => Some(delta),
            ScrollOutcome::Handled => None,
        }
    }

    pub(crate) fn viewer_scroll(
        &mut self,
        surface: ViewerSurface,
        ev: &ScrollEvent,
        cx: &mut Context<Self>,
    ) {
        if let Some(delta) = self.apply_viewer_scroll(surface, ev) {
            let detailed_gallery = self
                .modal
                .overlay
                .as_ref()
                .is_some_and(|ov| ov.mode == PreviewMode::Detail)
                && self.preview_source() == PreviewSource::Gallery;
            if detailed_gallery {
                if self.preview_neighbor_index(delta).is_some() {
                    self.preview_step(delta, cx);
                }
            } else {
                self.preview_step(delta, cx);
            }
        }
    }

    pub(crate) fn viewer_pinch(
        &mut self,
        surface: ViewerSurface,
        ev: &PinchEvent,
        _cx: &mut Context<Self>,
    ) {
        let Some(vp) = self.viewer_viewport(surface) else {
            return;
        };
        let pointer = (ev.position.x.as_f32(), ev.position.y.as_f32());
        let is_linux = ScrollEnv::current().is_linux;
        if let Some(viewer) = self.viewer_mut(surface) {
            viewer.pinch(&vp, ev.delta, pointer, is_linux);
        }
    }

    pub(crate) fn viewer_double_click(
        &mut self,
        surface: ViewerSurface,
        pointer: (f32, f32),
        _cx: &mut Context<Self>,
    ) {
        let Some(vp) = self.viewer_viewport(surface) else {
            return;
        };
        if let Some(viewer) = self.viewer_mut(surface) {
            viewer.double_click(&vp, pointer);
        }
    }

    pub(crate) fn viewer_drag_start(&mut self, surface: ViewerSurface, pointer: (f32, f32)) {
        self.begin_preview_drag_out(surface, pointer);
        let Some(vp) = self.viewer_viewport(surface) else {
            return;
        };
        if let Some(viewer) = self.viewer_mut(surface) {
            viewer.drag_start(&vp, pointer);
        }
    }

    /// 窗口级鼠标移动：拖出画布继续平移，`pressed_button != Left` 立即自愈取消。
    pub(crate) fn viewer_drag_move_window(
        &mut self,
        surface: ViewerSurface,
        pointer: (f32, f32),
        pressed_left: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let was_outside = surface == ViewerSurface::Overlay
            && self.interaction.preview_drag_out.as_ref().is_some_and(|drag| drag.outside)
            && self.interaction.compare_drag_preview.is_visible();
        let preview_changed = self.update_preview_drag_out(surface, pointer, pressed_left, window, cx);
        if !pressed_left {
            let had = self
                .viewer_mut(surface)
                .map(|viewer| {
                    let had = viewer.drag.is_some();
                    viewer.drag_end();
                    had
                })
                .unwrap_or(false);
            return preview_changed || had;
        }
        let outside = surface == ViewerSurface::Overlay
            && self.interaction.preview_drag_out.as_ref().is_some_and(|drag| drag.outside)
            && self.interaction.compare_drag_preview.is_visible();
        if outside || was_outside {
            // Resume the same pan at reentry without including the travel made outside.
            if let Some(viewer) = self.viewer_mut(surface)
                && viewer.drag.is_some()
            {
                viewer.drag = Some(pointer);
                viewer.dragged = true;
            }
            return preview_changed;
        }
        let active = self.viewer_ref(surface).is_some_and(|v| v.drag.is_some());
        if !active {
            return preview_changed;
        }
        let Some(vp) = self.viewer_viewport(surface) else {
            return preview_changed;
        };
        let moved = self
            .viewer_mut(surface)
            .map(|viewer| viewer.drag_move(&vp, pointer, true))
            .unwrap_or(false);
        preview_changed || moved
    }

    /// 窗口级松手：结束平移，并在详情预览窗外松手时打开独立对照窗。
    pub(crate) fn viewer_drag_end_at(
        &mut self,
        surface: ViewerSurface,
        pointer: (f32, f32),
        viewport: (f32, f32),
        anchor: (f32, f32),
        cx: &mut Context<Self>,
    ) -> bool {
        let had = self
            .viewer_mut(surface)
            .map(|viewer| {
                let had = viewer.drag.is_some();
                viewer.drag_end();
                had
            })
            .unwrap_or(false);
        let preview = self.finish_preview_drag_out(surface, pointer, viewport, anchor, cx);
        had || preview
    }

    /// 窗口失活/切图/关闭：全量清空拖拽与手势会话。
    pub(crate) fn cancel_viewer_interactions(&mut self) {
        if let Some(ov) = &mut self.modal.overlay {
            ov.viewer.cancel_interaction();
        }
        if let Some(st) = &mut self.modal.image_preview {
            st.viewer.cancel_interaction();
        }
        if self.interaction.preview_drag_out.take().is_some() {
            self.interaction.compare_drag_preview = Default::default();
        }
    }

    // ---------- 标签与工具栏动作：快看 / 详情 ----------

    fn viewer_zoom_text(&self, surface: ViewerSurface) -> String {
        let Some(vp) = self.viewer_viewport(surface) else {
            return crate::i18n::t("适应").to_string();
        };
        let scale = self.viewer_scale(surface, &vp);
        // 显式选择 1:1 时即使倍率恰好等于适应基准（100%），也显示原始大小百分比。
        if self
            .viewer_ref(surface)
            .is_some_and(|viewer| viewer.is_actual(&vp))
        {
            return format!("{}%", (scale * 100.0).round().max(1.0) as u32);
        }
        zoom_label(&vp, scale)
    }

    pub(crate) fn overlay_zoom_text(&self) -> String {
        self.viewer_zoom_text(ViewerSurface::Overlay)
    }

    pub(crate) fn overlay_is_fit(&self) -> bool {
        self.viewer_viewport(ViewerSurface::Overlay).is_some_and(|vp|
            self.viewer_ref(ViewerSurface::Overlay).is_some_and(|viewer| viewer.is_fit(&vp)))
    }

    pub(crate) fn overlay_is_actual(&self) -> bool {
        let Some(vp) = self.viewer_viewport(ViewerSurface::Overlay) else {
            return false;
        };
        self.viewer_ref(ViewerSurface::Overlay)
            .is_some_and(|viewer| viewer.is_actual(&vp))
    }

    /// 快看/详情当前是否已切到反色棋盘底。
    pub(crate) fn overlay_checkerboard_inverted(&self) -> bool {
        self.viewer_ref(ViewerSurface::Overlay)
            .is_some_and(|viewer| viewer.checkerboard.is_inverted())
    }

    /// 快看/详情「切反色底」：仅切换当前查看会话的棋盘格方案，不改图片原件与缓存。
    pub(crate) fn toggle_overlay_checkerboard(&mut self) {
        if let Some(viewer) = self.viewer_mut(ViewerSurface::Overlay) {
            viewer.toggle_checkerboard();
        }
    }

    pub(crate) fn overlay_zoom_step(&mut self, zoom_in: bool) {
        if let Some(vp) = self.viewer_viewport(ViewerSurface::Overlay) {
            if let Some(viewer) = self.viewer_mut(ViewerSurface::Overlay) {
                viewer.zoom_step(&vp, zoom_in);
            }
        }
    }

    pub(crate) fn overlay_reset_fit(&mut self) {
        if let Some(vp) = self.viewer_viewport(ViewerSurface::Overlay) {
            if let Some(viewer) = self.viewer_mut(ViewerSurface::Overlay) {
                viewer.reset_fit(&vp);
            }
        }
    }

    pub(crate) fn overlay_double_click(&mut self) {
        if let Some(vp) = self.viewer_viewport(ViewerSurface::Overlay) {
            let center = vp.center();
            if let Some(viewer) = self.viewer_mut(ViewerSurface::Overlay) {
                viewer.double_click(&vp, center);
            }
        }
    }

    /// `1` 键：切 1:1 真实像素。
    pub(crate) fn overlay_set_actual(&mut self) {
        if let Some(vp) = self.viewer_viewport(ViewerSurface::Overlay) {
            if let Some(viewer) = self.viewer_mut(ViewerSurface::Overlay) {
                viewer.set_actual(&vp);
            }
        }
    }

    /// `Cmd/Ctrl+0`：适应 ↔ 1:1 切换。
    pub(crate) fn overlay_toggle_actual(&mut self) {
        if let Some(vp) = self.viewer_viewport(ViewerSurface::Overlay) {
            if let Some(viewer) = self.viewer_mut(ViewerSurface::Overlay) {
                viewer.toggle_actual(&vp);
            }
        }
    }

    // ---------- 标签与工具栏动作：单图灯箱 ----------

    pub(crate) fn image_preview_zoom_text(&self) -> String {
        self.viewer_zoom_text(ViewerSurface::ImagePreview)
    }

    pub(crate) fn image_preview_is_actual(&self) -> bool {
        let Some(vp) = self.viewer_viewport(ViewerSurface::ImagePreview) else {
            return false;
        };
        self.viewer_ref(ViewerSurface::ImagePreview)
            .is_some_and(|viewer| viewer.is_actual(&vp))
    }

    pub(crate) fn image_preview_zoom_step(&mut self, zoom_in: bool) {
        if let Some(vp) = self.viewer_viewport(ViewerSurface::ImagePreview) {
            if let Some(viewer) = self.viewer_mut(ViewerSurface::ImagePreview) {
                viewer.zoom_step(&vp, zoom_in);
            }
        }
    }

    pub(crate) fn image_preview_reset_fit(&mut self) {
        if let Some(vp) = self.viewer_viewport(ViewerSurface::ImagePreview) {
            if let Some(viewer) = self.viewer_mut(ViewerSurface::ImagePreview) {
                viewer.reset_fit(&vp);
            }
        }
    }

    pub(crate) fn image_preview_double_click(&mut self) {
        if let Some(vp) = self.viewer_viewport(ViewerSurface::ImagePreview) {
            let center = vp.center();
            if let Some(viewer) = self.viewer_mut(ViewerSurface::ImagePreview) {
                viewer.double_click(&vp, center);
            }
        }
    }

    pub(crate) fn image_preview_set_actual(&mut self) {
        if let Some(vp) = self.viewer_viewport(ViewerSurface::ImagePreview) {
            if let Some(viewer) = self.viewer_mut(ViewerSurface::ImagePreview) {
                viewer.set_actual(&vp);
            }
        }
    }

    pub(crate) fn image_preview_toggle_actual(&mut self) {
        if let Some(vp) = self.viewer_viewport(ViewerSurface::ImagePreview) {
            if let Some(viewer) = self.viewer_mut(ViewerSurface::ImagePreview) {
                viewer.toggle_actual(&vp);
            }
        }
    }

    // ---------- devtools 验证命令 ----------

    /// 对当前打开着的预览层执行缩放动作，供隔离库 E2E 读取状态文件核验。
    /// 快看/详情优先；否则落到单图灯箱。返回是否有预览层接到这条命令。
    #[cfg(feature = "devtools")]
    pub(crate) fn apply_zoom_command(&mut self, key: &str, value: &str) -> bool {
        if self.modal.overlay.is_none() && self.modal.image_preview.is_none() {
            return false;
        }
        let surface = if self.modal.overlay.is_some() {
            ViewerSurface::Overlay
        } else {
            ViewerSurface::ImagePreview
        };
        match key {
            "zoom" => match value.to_ascii_lowercase().as_str() {
                "in" => {
                    if surface == ViewerSurface::Overlay {
                        self.overlay_zoom_step(true);
                    } else {
                        self.image_preview_zoom_step(true);
                    }
                }
                "out" => {
                    if surface == ViewerSurface::Overlay {
                        self.overlay_zoom_step(false);
                    } else {
                        self.image_preview_zoom_step(false);
                    }
                }
                "reset" => {
                    if surface == ViewerSurface::Overlay {
                        self.overlay_reset_fit();
                    } else {
                        self.image_preview_reset_fit();
                    }
                }
                "double" => {
                    if surface == ViewerSurface::Overlay {
                        self.overlay_double_click();
                    } else {
                        self.image_preview_double_click();
                    }
                }
                "fit" => {
                    if surface == ViewerSurface::Overlay {
                        self.overlay_toggle_actual();
                    } else {
                        self.image_preview_toggle_actual();
                    }
                }
                _ => return false,
            },
            "wheel" => {
                let raw = value.trim();
                // `wheel=<dy>` = 普通鼠标滚轮（换算成 Lines）；`wheel=<dy>:zoom` 模拟 Cmd/Ctrl+滚轮。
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
                let Some(vp) = self.viewer_viewport(surface) else {
                    return false;
                };
                let (cx, cy) = vp.center();
                let mut modifiers = Modifiers::default();
                modifiers.control = zoom_modifier;
                let ev = ScrollEvent {
                    position: point(px(cx), px(cy)),
                    delta: ScrollDelta::Lines(point(0.0, dy / crate::ui::image_viewer::WHEEL_LINE_PX)),
                    modifiers,
                    touch_phase: TouchPhase::Moved,
                    source: ScrollSource::Pointer,
                };
                let _ = self.apply_viewer_scroll(surface, &ev);
            }
            "pinch" => {
                let Ok(delta) = value.trim().parse::<f32>() else {
                    return false;
                };
                if !delta.is_finite() {
                    return false;
                }
                let Some(vp) = self.viewer_viewport(surface) else {
                    return false;
                };
                let pointer = vp.center();
                let is_linux = ScrollEnv::current().is_linux;
                if let Some(viewer) = self.viewer_mut(surface) {
                    viewer.pinch(&vp, delta, pointer, is_linux);
                }
            }
            "pan" => {
                // `pan=<dx>:<dy>`：模拟拖拽平移位移（逻辑像素）。
                let Some((dx, dy)) = value.trim().split_once(':').and_then(|(x, y)| {
                    Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?))
                }) else {
                    return false;
                };
                if !dx.is_finite() || !dy.is_finite() {
                    return false;
                }
                if let Some(vp) = self.viewer_viewport(surface) {
                    if let Some(viewer) = self.viewer_mut(surface) {
                        viewer.pan_by(&vp, (dx, dy));
                    }
                }
            }
            _ => return false,
        }
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        true
    }
}
