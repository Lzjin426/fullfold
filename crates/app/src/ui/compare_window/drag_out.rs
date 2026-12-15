//! 把图片直接拖出主窗口外松手：自动识别为「打开独立对照窗」。
//!
//! - 窗内拖拽仍走 GPUI 原有 `DragItems` / `DragQuietImages` 侧栏归类拖放，互不冲突；
//! - 只有鼠标越出主窗口视口并在窗外松手、且拖拽对象是单张图片时才打开对照窗；
//! - 松手位置附近定位新窗口，绝不往桌面写任何副本文件。

use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::*;

use crate::api::{ItemId, ItemKind};
use crate::palette::RADIUS_PILL;
use crate::ui::image_viewer::ViewerSurface;
use crate::ui::widgets::{icon_el, pill_shadow};
use crate::{AppView, PreviewMode, QuietDragItem};

use super::logic::{
    DragOutPayload, DragOutState, PreviewDragOutState, drag_release_opens_compare,
    pointer_outside_viewport,
};

impl AppView {
    /// 主图库网格/行拖拽：记录载荷与是否越出视口（由 root 的 on_drag_move 驱动）。
    pub(crate) fn note_compare_drag_library(
        &mut self,
        ids: Vec<ItemId>,
        local: (f32, f32),
        viewport: (f32, f32),
    ) {
        let eligible = ids.len() == 1
            && self
                .collection
                .items
                .iter()
                .any(|item| item.id == ids[0] && item.kind == ItemKind::Image);
        let outside = pointer_outside_viewport(local, viewport);
        self.interaction.drag_out = Some(DragOutState {
            payload: DragOutPayload::Library(ids),
            eligible,
            outside,
            local,
        });
    }

    /// 外部仓库图库卡片/列表行拖拽：同上，独立载荷类型不与侧栏归类混用。
    pub(crate) fn note_compare_drag_quiet(
        &mut self,
        items: Vec<QuietDragItem>,
        local: (f32, f32),
        viewport: (f32, f32),
    ) {
        let eligible = items.len() == 1;
        let outside = pointer_outside_viewport(local, viewport);
        self.interaction.drag_out = Some(DragOutState {
            payload: DragOutPayload::Quiet(items),
            eligible,
            outside,
            local,
        });
    }

    /// 主窗口松手：仅「窗外松手 + 单张图片」打开独立对照窗；窗内松手交回原归类路径。
    pub(crate) fn handle_compare_drag_release(
        &mut self,
        local: (f32, f32),
        viewport: (f32, f32),
        origin: (f32, f32),
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(state) = self.interaction.drag_out.take() else {
            return false;
        };
        let release_outside = pointer_outside_viewport(local, viewport);
        if !drag_release_opens_compare(release_outside, false, state.eligible) {
            return false;
        }
        let anchor = Some((origin.0 + local.0, origin.1 + local.1));
        match state.payload {
            DragOutPayload::Library(ids) => {
                if let Some(id) = ids.first().filter(|_| ids.len() == 1) {
                    self.open_compare_window_gallery(id, anchor, cx);
                }
            }
            DragOutPayload::Quiet(items) => {
                if let Some(item) = items.into_iter().next() {
                    self.open_compare_window_quiet(
                        item.abs,
                        Some(item.name),
                        None,
                        anchor,
                        cx,
                    );
                }
            }
        }
        true
    }

    /// 越界拖拽的轻提示：跟随（钳制在主窗内）显示「松手打开独立对照窗」。
    pub(crate) fn render_compare_drag_hint(&self) -> Option<Div> {
        let p = self.palette;
        let local = self
            .interaction
            .drag_out
            .as_ref()
            .filter(|state| state.outside && state.eligible)
            .map(|state| state.local)
            .or_else(|| {
                self.interaction
                    .preview_drag_out
                    .as_ref()
                    .filter(|state| state.outside)
                    .map(|state| state.local)
            })?;
        let w = 176.0;
        let h = 30.0;
        let max_x = (self.viewport_w - w - 8.0).max(8.0);
        let max_y = (self.viewport_h - h - 8.0).max(8.0);
        let x = (local.0 - w * 0.5).clamp(8.0, max_x);
        let y = (local.1 - h * 0.5).clamp(8.0, max_y);
        Some(
            h_flex()
                .absolute()
                .left(px(x))
                .top(px(y))
                .h(px(h))
                .px(px(11.))
                .gap(px(6.))
                .rounded(px(RADIUS_PILL))
                .bg(p.raised)
                .border_1()
                .border_color(p.border)
                .shadow(pill_shadow(p.is_dark))
                .items_center()
                .occlude()
                .child(icon_el(IconName::AppWindow, 12., p.accent))
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.text)
                        .child(crate::i18n::t("松手打开独立对照窗")),
                ),
        )
    }

    /// 主窗口绘制期注册窗口级 MouseUp 监听：窗外松手也能收到（不依赖元素命中）。
    pub(crate) fn render_compare_drag_watcher(
        &self,
        cx: &Context<Self>,
    ) -> impl IntoElement + 'static {
        let weak = cx.weak_entity();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let up_weak = weak.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || ev.button != MouseButton::Left {
                        return;
                    }
                    let local = (ev.position.x.as_f32(), ev.position.y.as_f32());
                    let vp = window.viewport_size();
                    let viewport = (vp.width.as_f32(), vp.height.as_f32());
                    let bounds = window.bounds();
                    let origin = (bounds.origin.x.as_f32(), bounds.origin.y.as_f32());
                    let _ = up_weak.update(cx, |app, cx| {
                        if app.handle_compare_drag_release(local, viewport, origin, cx) {
                            cx.notify();
                        }
                    });
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    // ---------- 详情预览直接拖出窗外 ----------

    /// 详情预览按下左键：只有按在图片本体上才开始记录潜在拖出。
    pub(crate) fn begin_preview_drag_out(&mut self, surface: ViewerSurface, pointer: (f32, f32)) {
        self.interaction.preview_drag_out = None;
        if surface != ViewerSurface::Overlay {
            return;
        }
        let Some(ov) = &self.modal.overlay else {
            return;
        };
        let (mode, source, index) = (ov.mode, ov.source, ov.index);
        if mode != PreviewMode::Detail {
            return;
        }
        let Some(vp) = self.viewer_viewport(surface) else {
            return;
        };
        let scale = self.viewer_scale(surface, &vp);
        let pan = self.viewer_pan(surface);
        if vp.contains_image_point(scale, pan, pointer) {
            self.interaction.preview_drag_out = Some(PreviewDragOutState {
                source,
                index,
                outside: false,
                local: pointer,
            });
        }
    }

    /// 详情预览窗口级移动：更新越界标记与提示位置。
    pub(crate) fn update_preview_drag_out(
        &mut self,
        surface: ViewerSurface,
        pointer: (f32, f32),
        pressed_left: bool,
    ) -> bool {
        if surface != ViewerSurface::Overlay {
            return false;
        }
        if !pressed_left {
            return self.interaction.preview_drag_out.take().is_some();
        }
        let viewport = (self.viewport_w, self.viewport_h);
        let Some(state) = &mut self.interaction.preview_drag_out else {
            return false;
        };
        let outside = pointer_outside_viewport(pointer, viewport);
        if state.outside == outside && state.local == pointer {
            return false;
        }
        state.outside = outside;
        state.local = pointer;
        true
    }

    /// 详情预览松手：窗外松手则打开对应图片的独立对照窗。
    pub(crate) fn finish_preview_drag_out(
        &mut self,
        surface: ViewerSurface,
        pointer: (f32, f32),
        viewport: (f32, f32),
        origin: (f32, f32),
        cx: &mut Context<Self>,
    ) -> bool {
        if surface != ViewerSurface::Overlay {
            return false;
        }
        let Some(state) = self.interaction.preview_drag_out.take() else {
            return false;
        };
        let release_outside = pointer_outside_viewport(pointer, viewport);
        if drag_release_opens_compare(release_outside, false, true) {
            let anchor = Some((origin.0 + pointer.0, origin.1 + pointer.1));
            self.open_compare_window_for_preview_source(state.source, state.index, anchor, cx);
        }
        true
    }
}
