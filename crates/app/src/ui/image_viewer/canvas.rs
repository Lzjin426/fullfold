//! 全仓唯一图片画布原语：空格快看、详情大图、阅读器/快照单图灯箱共用。
//!
//! - 图像块使用 `.absolute()` 精确坐标定位，彻底规避 Flexbox `flex_shrink` 压扁；
//! - 画布 `canvas` 探针回写实测 `Bounds<Pixels>`，视口变化自动重钳制；
//! - 窗口级 `on_mouse_event(Move/Up)` + `pressed_button` 实时自愈，拖出视口不粘手；
//! - 统一 `on_scroll` / `on_pinch` / 全画布双击 / 抓手光标；
//! - 统一走 `asset_img`（兼容 wasm32），放大溢出时收敛圆角与阴影。

use std::path::PathBuf;

use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::palette::{inner_border_radius, mix};
use crate::{AppView, PreviewAssetState, PreviewReveal};

use super::state::ViewerSurface;

/// 画布内容来源：图库/Quiet 预览资源，或单图灯箱本地路径/URL。
pub(crate) enum ViewerAsset {
    Preview(PreviewAssetState),
    /// 单图灯箱本地路径 + 可选静态首帧回退（动图原件使用）。
    Path {
        path: PathBuf,
        fallback: Option<PathBuf>,
    },
}

/// 一次画布渲染的配置（由各入口按自身卡片/容器语义填充）。
pub(crate) struct ImageViewerCanvas {
    pub id: &'static str,
    pub surface: ViewerSurface,
    pub asset: ViewerAsset,
    pub image_radius: f32,
    pub image_border: Option<Hsla>,
    pub image_shadow: bool,
    pub reveal: Option<PreviewReveal>,
    pub placeholder_colors: (Hsla, Hsla),
    pub body_bg: Hsla,
    /// 是否启用图库大图媒体标注（右键在这标注、面板打开时点图新增、编号层）。
    pub media_notes: bool,
    /// 仅作用于图片本体（不动画布/控件）的左右切图位移与透明度。
    pub image_offset_x: f32,
    pub image_opacity: f32,
}

impl AppView {
    /// 全仓统一图片画布原语。调用方负责给返回值设置尺寸/圆角（如 `.flex_1()` 或 `.h(px(..))`）。
    pub(crate) fn render_image_viewer_canvas(
        &mut self,
        config: ImageViewerCanvas,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let surface = config.surface;
        let Some(vp) = self.viewer_viewport(surface) else {
            return div().id(format!("{}:missing", config.id));
        };
        let scale = self.viewer_scale(surface, &vp);
        let pan = self.viewer_pan(surface);
        let dragging = self.viewer_dragging(surface);
        let can_pan = vp.can_pan(scale);
        let (content_w, content_h) = vp.content_size(scale);
        let overflowing = content_w > vp.rect.w + 0.5 || content_h > vp.rect.h + 0.5;
        let oversized = content_w > 4096.0 || content_h > 4096.0
            || content_w * content_h > 16_000_000.0;
        let radius = if overflowing { 0.0 } else { config.image_radius };
        let shadow = config.image_shadow && !overflowing && !oversized;

        let image_bg = match &config.asset {
            ViewerAsset::Preview(PreviewAssetState::Ready { .. })
            | ViewerAsset::Preview(PreviewAssetState::Underlay(_))
            | ViewerAsset::Path { .. } => {
                crate::palette::transparent()
            }
            ViewerAsset::Preview(_) => mix(config.placeholder_colors.0, config.placeholder_colors.1, 0.25),
        };
        let image_transparent = match &config.asset {
            ViewerAsset::Preview(asset) => {
                crate::transparency::preview_asset_has_transparency(asset)
            }
            ViewerAsset::Path { path, fallback } => {
                if crate::animated_images::needs_static_fallback(path) {
                    fallback
                        .as_deref()
                        .is_some_and(crate::transparency::path_may_have_transparency)
                } else {
                    crate::transparency::path_may_have_transparency(path)
                }
            }
        };
        let checkerboard_dark = self.viewer_checkerboard_dark(surface, p.is_dark);
        // 透明图使用方案 A 棋盘格外沿 1px 边框，不再叠加业务卡片的通用描边。
        let image_border = if image_transparent {
            None
        } else {
            config.image_border
        };

        // 绝对定位坐标：中心对齐 + pan，绝不进入 flex 主轴参与压缩。
        let x = (vp.rect.w - content_w) * 0.5 + pan.0 + config.image_offset_x;
        let y = (vp.rect.h - content_h) * 0.5 + pan.1;
        let cache = self.library.reader_image_cache.clone();
        let inner: AnyElement = match config.asset {
            ViewerAsset::Preview(asset) => self
                .preview_asset_card(asset, radius, config.reveal.clone(), &config.id, window, cx)
                .into_any_element(),
            ViewerAsset::Path { path, fallback } => {
                ready_path_card(path, fallback, radius, &cache, window, cx).into_any_element()
            }
        };

        let native_detail_drag = surface == ViewerSurface::Overlay
            && self.interaction.preview_drag_out.is_some()
            && self.interaction.compare_drag_preview.is_visible();
        let image_box = div()
            .id(format!("{}:box", config.id))
            .when(native_detail_drag, |image| image.opacity(0.))
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(content_w))
            .h(px(content_h))
            .when(config.image_opacity < 0.999, |d| d.opacity(config.image_opacity.clamp(0.0, 1.0)))
            .rounded(px(radius))
            .bg(image_bg)
            .overflow_hidden()
            .when(shadow, |d| d.shadow(crate::ui::widgets::popup_shadow(p.is_dark)))
            .when_some(image_border, |d, border| {
                d.border_1().border_color(border)
            })
            .when(image_transparent, |d| {
                d.child(crate::ui::widgets::checkerboard_backdrop(
                    checkerboard_dark,
                    radius,
                ))
            })
            .child(inner)
            .when(image_transparent, |d| {
                d.child(crate::ui::widgets::checkerboard_edge_overlay(
                    checkerboard_dark,
                    radius,
                ))
            });

        // 窗口级拖拽承接 + 实测 bounds 探针。
        let weak = cx.weak_entity();
        let bounds_slot = self.viewer_bounds_slot(surface);
        let probe_weak = weak.clone();
        let paint_weak = weak;
        let probe = canvas(
            move |bounds, _window, cx| {
                let rect = super::ViewerRect::new(
                    bounds.origin.x.as_f32(),
                    bounds.origin.y.as_f32(),
                    bounds.size.width.as_f32(),
                    bounds.size.height.as_f32(),
                );
                if bounds_slot.get() != Some(rect) {
                    bounds_slot.set(Some(rect));
                    cx.defer(move |cx| {
                        let _ = probe_weak.update(cx, |app, cx| {
                            if app.sync_viewer_viewport(surface) {
                                cx.notify();
                            }
                        });
                    });
                }
            },
            move |_bounds, _, window, _cx| {
                let move_weak = paint_weak.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let pressed = ev.pressed_button == Some(MouseButton::Left);
                    let pos = (ev.position.x.as_f32(), ev.position.y.as_f32());
                    let _ = move_weak.update(cx, |app, cx| {
                        if app.viewer_drag_move_window(surface, pos, pressed, window, cx) {
                            cx.notify();
                        }
                    });
                });
                let up_weak = paint_weak.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture || ev.button != MouseButton::Left {
                        return;
                    }
                    let pointer = (ev.position.x.as_f32(), ev.position.y.as_f32());
                    let vp = window.viewport_size();
                    let viewport = (vp.width.as_f32(), vp.height.as_f32());
                    let anchor = crate::platform::compare_window::global_point(window, pointer);
                    let _ = up_weak.update(cx, |app, cx| {
                        if app.viewer_drag_end_at(surface, pointer, viewport, anchor, cx) {
                            cx.notify();
                        }
                    });
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();

        let media_notes_pins = if config.media_notes {
            self.render_media_note_pins(surface, &vp, scale, pan, cx)
        } else {
            None
        };
        let marking = config.media_notes
            && surface == ViewerSurface::Overlay
            && self
                .media_notes_image_target()
                .is_some_and(|target| self.media_notes.panel_open_for(&target));
        let mut root = div()
            .id(config.id)
            .relative()
            .overflow_hidden()
            .bg(config.body_bg)
            .when(dragging, |d| d.cursor(CursorStyle::ClosedHand))
            .when(!dragging && can_pan, |d| d.cursor(CursorStyle::OpenHand))
            .when(marking && !dragging && !can_pan, |d| d.cursor(CursorStyle::Crosshair))
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                this.viewer_scroll(surface, ev, cx);
                cx.notify();
            }))
            .on_pinch(cx.listener(move |this, ev: &PinchEvent, _, cx| {
                this.viewer_pinch(surface, ev, cx);
                cx.notify();
            }))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                if ev.click_count() >= 2 {
                    let annotating = config.media_notes
                        && this
                            .media_notes_image_target()
                            .is_some_and(|target| this.media_notes.panel_open_for(&target));
                    if annotating {
                        return;
                    }
                    let pointer = (ev.position().x.as_f32(), ev.position().y.as_f32());
                    this.viewer_double_click(surface, pointer, cx);
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    let pointer = (ev.position.x.as_f32(), ev.position.y.as_f32());
                    if config.media_notes
                        && this.media_notes_canvas_left_down_with_window(
                            surface, pointer, window, cx,
                        )
                    {
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    this.viewer_drag_start(surface, pointer);
                    cx.notify();
                }),
            )
            .child(probe)
            .child(image_box);
        if config.media_notes {
            root = root.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    let pointer = (ev.position.x.as_f32(), ev.position.y.as_f32());
                    if this.media_notes_canvas_right_click(surface, pointer, cx) {
                        cx.stop_propagation();
                    }
                }),
            );
        }
        if let Some(pins) = media_notes_pins {
            root = root.child(pins);
        }
        root
    }
}

/// 单图灯箱（阅读器/快照/URL）原图卡片：与图库 Ready 态一致的圆角与加载方式。
fn ready_path_card(
    path: PathBuf,
    fallback: Option<PathBuf>,
    radius: f32,
    cache: &Entity<crate::image_cache::BudgetedImageCache>,
    window: &mut Window,
    cx: &mut Context<AppView>,
) -> Div {
    let mut path = path;
    if crate::animated_images::needs_static_fallback(&path) {
        if let Some(static_path) = fallback.clone() {
            path = static_path;
        }
    }
    if let Some(animated) = crate::ui::animated_image::animated_or_none(
        window,
        cx,
        &format!("lightbox:{}", path.display()),
        Some(path.clone()),
        fallback.clone(),
        ObjectFit::Contain,
        radius,
        true,
    ) {
        return div().relative().size_full().child(animated);
    }
    if crate::animated_images::needs_static_fallback(&path) {
        // 动效 AVIF / 未知容器无安全首帧：不直连 GPUI `img(原件)`。
        return div().relative().size_full().child(
            img(crate::ui::animated_image::placeholder_image_source())
                .absolute()
                .inset_0()
                .size_full(),
        );
    }
    div().relative().size_full().child(
        crate::ui::widgets::asset_img(path)
            .absolute()
            .inset_0()
            .size_full()
            .rounded(px(inner_border_radius(radius, 0.0)))
            .object_fit(ObjectFit::Contain)
            .image_cache(cache),
    )
}
