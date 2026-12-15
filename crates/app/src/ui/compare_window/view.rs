//! 独立单图对照窗视图：纯净画布 + 悬停轻量顶栏 + 与主界面一致的看图交互。

use gpui_kit::assets::IconName;
use gpui_kit::component::{Theme, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use web_time::Instant;

use crate::motion::{Curve, FADE_IN_MS, FADE_OUT_MS, Tween};
use crate::palette::{self, Palette, alpha_mul};
use crate::ui::image_viewer::{ImageViewerState, ScrollEnv, ViewerRect, ViewerViewport};
use crate::ui::widgets::{asset_img, icon_el, pill_shadow};
use crate::{PreviewAssetState, underlay_visible};

use super::logic::{
    COMPARE_TOPBAR_H, COMPARE_TOPBAR_HOT_H, COMPARE_TOPBAR_SIDE, COMPARE_TOPBAR_TOP,
    compare_pin_toggled,
};

/// 打开对照窗时传入的初始内容。
pub(crate) struct CompareWindowSpec {
    pub title: String,
    pub dims: Option<(u32, u32)>,
    pub asset: PreviewAssetState,
}

/// 独立单图对照窗的视图实体。
pub(crate) struct CompareWindowView {
    title: String,
    dims: Option<(u32, u32)>,
    asset: PreviewAssetState,
    viewer: ImageViewerState,
    pinned: bool,
    image_cache: Entity<crate::image_cache::BudgetedImageCache>,
    focus: FocusHandle,
    /// 指针位于顶部热区（由窗口级鼠标事件驱动）。
    top_hot: bool,
    /// 指针位于窗口内。
    window_hovered: bool,
    toolbar_target: f32,
    toolbar_tween: Tween,
    hovered: Option<&'static str>,
    _active_sub: Option<Subscription>,
}

/// 当前主题对应的界面色板（跟随全局 Theme 自动切换）。
fn current_palette(cx: &App) -> Palette {
    if Theme::global(cx).is_dark() {
        Palette::dark()
    } else {
        Palette::light()
    }
}

impl CompareWindowView {
    pub(crate) fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        spec: CompareWindowSpec,
    ) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let active_sub = cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                this.focus.focus(window, cx);
            } else {
                this.top_hot = false;
                this.window_hovered = false;
                this.sync_toolbar(cx);
            }
        });
        let image_cache = cx.new(|_| {
            crate::image_cache::BudgetedImageCache::new(crate::image_cache::IMAGE_BUDGET_BYTES)
        });
        Self {
            title: spec.title,
            dims: spec.dims,
            asset: spec.asset,
            viewer: ImageViewerState::new(),
            pinned: false,
            image_cache,
            focus,
            top_hot: false,
            window_hovered: false,
            toolbar_target: 0.0,
            toolbar_tween: Tween::new(0.0),
            hovered: None,
            _active_sub: Some(active_sub),
        }
    }

    pub(crate) fn set_asset(&mut self, asset: PreviewAssetState) {
        self.asset = asset;
    }

    /// 真正调用平台置顶 API 并同步按钮状态（Linux/wasm 无原生能力时仍允许按钮态切换）。
    pub(crate) fn apply_pin(&mut self, pinned: bool, window: &mut Window, cx: &mut Context<Self>) {
        let applied = crate::platform::compare_window::set_always_on_top(window, pinned);
        if applied || !crate::platform::compare_window::supports_always_on_top() {
            self.pinned = pinned;
        }
        cx.notify();
    }

    pub(crate) fn toggle_pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = compare_pin_toggled(self.pinned);
        self.apply_pin(next, window, cx);
    }

    fn dims_f32(&self) -> Option<(f32, f32)> {
        self.dims
            .filter(|(w, h)| *w >= 1 && *h >= 1)
            .map(|(w, h)| (w as f32, h as f32))
    }

    fn viewport_for_size(&self, size: (f32, f32)) -> ViewerViewport {
        let rect = ViewerRect::new(0.0, 0.0, size.0.max(1.0), size.1.max(1.0));
        ViewerViewport::new(rect, self.dims_f32())
    }

    fn current_viewport(&self, window: &Window) -> ViewerViewport {
        let size = window.viewport_size();
        self.viewport_for_size((size.width.as_f32(), size.height.as_f32()))
    }

    /// 顶栏显隐目标切换：指针进入顶部热区柔和浮现，移开后淡淡隐藏。
    fn sync_toolbar(&mut self, cx: &mut Context<Self>) {
        let target = if self.top_hot && self.window_hovered {
            1.0
        } else {
            0.0
        };
        if (self.toolbar_target - target).abs() < 0.001 {
            return;
        }
        self.toolbar_target = target;
        let duration = if target > 0.5 {
            FADE_IN_MS
        } else {
            FADE_OUT_MS
        };
        self.toolbar_tween
            .retarget(target, duration, Curve::EaseOut, Instant::now());
        cx.notify();
    }

    fn on_pointer_move(
        &mut self,
        pos: (f32, f32),
        pressed: bool,
        hovered: bool,
        vp_size: (f32, f32),
        cx: &mut Context<Self>,
    ) {
        let top_hot = hovered && pos.1 <= COMPARE_TOPBAR_HOT_H;
        let hot_changed = self.top_hot != top_hot || self.window_hovered != hovered;
        self.top_hot = top_hot;
        self.window_hovered = hovered;
        let vp = self.viewport_for_size(vp_size);
        let mut changed = false;
        if pressed {
            if self.viewer.drag.is_some() {
                changed |= self.viewer.drag_move(&vp, pos, true);
            }
        } else {
            // 窗口失焦/松手事件丢失时自愈取消拖拽，绝不粘手。
            changed |= self.viewer.drag_move(&vp, pos, false);
        }
        if hot_changed {
            self.sync_toolbar(cx);
        }
        if changed {
            cx.notify();
        }
    }

    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        window.remove_window();
        cx.notify();
    }

    fn handle_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev.is_held {
            return;
        }
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;
        let close = key == "escape" && !mods.control && !mods.platform && !mods.alt
            || key.eq_ignore_ascii_case("w") && (mods.control || mods.platform);
        if close {
            self.close(window, cx);
            cx.stop_propagation();
        }
    }

    fn render_image_state(&self, p: &Palette) -> Div {
        match &self.asset {
            PreviewAssetState::Ready { path, underlay } => {
                let mut card = div().relative().size_full();
                if let Some(underlay) = underlay_visible(path, underlay.clone()) {
                    card = card.child(
                        asset_img(underlay)
                            .absolute()
                            .inset_0()
                            .size_full()
                            .object_fit(ObjectFit::Contain)
                            .image_cache(&self.image_cache),
                    );
                }
                card.child(
                    asset_img(path)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Contain)
                        .image_cache(&self.image_cache),
                )
            }
            PreviewAssetState::Loading => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("正在加载原图…")),
                ),
            PreviewAssetState::Missing(reason) => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .px(px(18.))
                .child(icon_el(IconName::CircleAlert, 24., p.text_tertiary))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text)
                        .child(crate::i18n::t("原图文件丢失")),
                )
                .child(
                    div()
                        .max_w(px(320.))
                        .text_size(px(11.5))
                        .text_color(p.text_tertiary)
                        .text_center()
                        .child(reason.clone()),
                ),
            PreviewAssetState::Placeholder => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(5.))
                .child(
                    div()
                        .text_size(px(13.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_secondary)
                        .child(crate::i18n::t("示范图库素材")),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(p.text_tertiary)
                        .child(crate::i18n::t("无本地原图，仅用于界面演示")),
                ),
        }
    }

    fn toolbar_button(key: &'static str, hovered: bool, p: &Palette) -> Stateful<Div> {
        div()
            .id(key)
            .w(px(28.))
            .h(px(28.))
            .rounded(px(7.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(alpha_mul(p.hover, if hovered { 1.0 } else { 0.0 }))
    }

    fn render_toolbar(
        &mut self,
        p: &Palette,
        alpha: f32,
        zoom_text: String,
        vp: &ViewerViewport,
        cx: &mut Context<Self>,
    ) -> Div {
        let hover = self.hovered;
        let side = if crate::platform::caps().is_macos {
            76.0
        } else {
            COMPARE_TOPBAR_SIDE
        };
        let title_block = h_flex()
            .flex_1()
            .min_w(px(0.))
            .h(px(28.))
            .items_center()
            .gap(px(8.))
            .window_control_area(WindowControlArea::Drag)
            .child(
                div()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .child(self.title.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(11.5))
                    .text_color(p.text_tertiary)
                    .child(zoom_text),
            );

        // 窗口置顶：唯一的开关图标，激活态用强调蓝实底 + 白图标清晰可辨；绝不出现透明度滑块。
        let pin_fg = if self.pinned {
            white()
        } else if hover == Some("compare:pin") {
            p.text
        } else {
            p.text_secondary
        };
        let pin_bg = if self.pinned {
            p.accent
        } else if hover == Some("compare:pin") {
            p.hover
        } else {
            palette::transparent()
        };
        let pin_btn = div()
            .id("compare:pin")
            .w(px(28.))
            .h(px(28.))
            .rounded(px(7.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(pin_bg)
            .child(icon_el(IconName::Pin, 14., pin_fg))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.hovered = if *h { Some("compare:pin") } else { None };
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.toggle_pin(window, cx);
            }));

        let fit_active = self.viewer.is_fit(vp);
        let fit_btn = Self::toolbar_button("compare:fit", hover == Some("compare:fit"), p)
            .px(px(7.))
            .w_auto()
            .when(fit_active, |d| d.bg(p.accent_soft))
            .child(
                div()
                    .text_size(px(11.5))
                    .font_weight(if fit_active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if fit_active { p.accent } else { p.text_secondary })
                    .child(crate::i18n::t("适应")),
            )
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.hovered = if *h { Some("compare:fit") } else { None };
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                let vp = this.current_viewport(window);
                this.viewer.reset_fit(&vp);
                cx.notify();
            }));

        let actual_active = self.viewer.is_actual(vp);
        let actual_btn = Self::toolbar_button("compare:actual", hover == Some("compare:actual"), p)
            .px(px(7.))
            .w_auto()
            .when(actual_active, |d| d.bg(p.accent_soft))
            .child(
                div()
                    .text_size(px(11.5))
                    .font_weight(if actual_active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if actual_active { p.accent } else { p.text_secondary })
                    .child("1:1"),
            )
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.hovered = if *h { Some("compare:actual") } else { None };
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                let vp = this.current_viewport(window);
                this.viewer.set_actual(&vp);
                cx.notify();
            }));

        let close_fg = if hover == Some("compare:close") {
            p.danger
        } else {
            p.text_secondary
        };
        let close_btn = Self::toolbar_button("compare:close", hover == Some("compare:close"), p)
            .when(hover == Some("compare:close"), |d| {
                d.bg(alpha_mul(p.danger, 0.10))
            })
            .child(icon_el(IconName::X, 14., close_fg))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.hovered = if *h { Some("compare:close") } else { None };
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.close(window, cx);
            }));

        h_flex()
            .absolute()
            .top(px(COMPARE_TOPBAR_TOP))
            .left(px(side))
            .right(px(side))
            .h(px(COMPARE_TOPBAR_H))
            .px(px(10.))
            .gap(px(4.))
            .items_center()
            .rounded(px(palette::RADIUS_CONTROL))
            .bg(alpha_mul(p.raised, 0.92))
            .border_1()
            .border_color(alpha_mul(p.border, 0.85))
            .shadow(pill_shadow(p.is_dark))
            .occlude()
            .opacity(alpha)
            .child(title_block)
            .child(pin_btn)
            .child(fit_btn)
            .child(actual_btn)
            .child(close_btn)
    }

    fn render_canvas_watcher(&self, cx: &Context<Self>) -> impl IntoElement + 'static {
        let weak = cx.weak_entity();
        let paint_weak = weak.clone();
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let move_weak = paint_weak.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let pos = (ev.position.x.as_f32(), ev.position.y.as_f32());
                    let pressed = ev.pressed_button == Some(MouseButton::Left);
                    let size = window.viewport_size();
                    let vp_size = (size.width.as_f32(), size.height.as_f32());
                    // 能收到窗口级 MouseMove（含非客户区平移后的拖动热区）即说明指针在窗口内。
                    let hovered = true;
                    let _ = move_weak.update(cx, |view, cx| {
                        view.on_pointer_move(pos, pressed, hovered, vp_size, cx);
                    });
                });
                let up_weak = paint_weak.clone();
                window.on_mouse_event(move |_ev: &MouseUpEvent, phase, _window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let _ = up_weak.update(cx, |view, cx| {
                        let had = view.viewer.drag.is_some();
                        view.viewer.drag_end();
                        if had {
                            cx.notify();
                        }
                    });
                });
                let exit_weak = paint_weak;
                window.on_mouse_event(move |_ev: &MouseExitEvent, phase, _window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let _ = exit_weak.update(cx, |view, cx| {
                        view.top_hot = false;
                        view.window_hovered = false;
                        view.sync_toolbar(cx);
                    });
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}

impl Render for CompareWindowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = current_palette(cx);
        // 指针离开窗口（平台坐标兜底，避免 HTCAPTION 区误报）时立即开始顶栏淡出。
        if !crate::platform::compare_window::pointer_inside_window(window)
            && (self.window_hovered || self.top_hot)
        {
            self.window_hovered = false;
            self.top_hot = false;
            if self.toolbar_target > 0.5 {
                self.toolbar_target = 0.0;
                self.toolbar_tween
                    .retarget(0.0, FADE_OUT_MS, Curve::EaseOut, Instant::now());
            }
        }
        let size = window.viewport_size();
        let vp_size = (size.width.as_f32(), size.height.as_f32());
        let vp = self.viewport_for_size(vp_size);
        self.viewer.sync_viewport(&vp);
        let scale = if self.viewer.scale > 0.0 {
            self.viewer.scale
        } else {
            vp.base_scale()
        };
        let (content_w, content_h) = vp.content_size(scale);
        let x = (vp.rect.w - content_w) * 0.5 + self.viewer.pan.0;
        let y = (vp.rect.h - content_h) * 0.5 + self.viewer.pan.1;
        let dragging = self.viewer.drag.is_some();
        let can_pan = vp.can_pan(scale);
        let zoom_text = format!("{}%", (scale * 100.0).round().max(1.0) as u32);

        let now = Instant::now();
        let toolbar_alpha = self.toolbar_tween.value(now).clamp(0.0, 1.0);
        if !self.toolbar_tween.done(now) {
            window.request_animation_frame();
        }
        let toolbar = (toolbar_alpha > 0.01)
            .then(|| self.render_toolbar(&p, toolbar_alpha, zoom_text, &vp, cx));

        let image_box = div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(content_w))
            .h(px(content_h))
            .child(self.render_image_state(&p));

        let top_drag_strip = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(32.))
            .window_control_area(WindowControlArea::Drag);

        let watcher = self.render_canvas_watcher(cx);
        let focus = self.focus.clone();

        div()
            .id("compare-window-root")
            .relative()
            .size_full()
            .overflow_hidden()
            .track_focus(&focus)
            .bg(p.canvas)
            .text_color(p.text)
            .text_size(px(13.))
            .when(dragging, |d| d.cursor(CursorStyle::ClosedHand))
            .when(!dragging && can_pan, |d| d.cursor(CursorStyle::OpenHand))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                this.handle_key(ev, window, cx);
            }))
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, window, cx| {
                let vp = this.current_viewport(window);
                let _ = this.viewer.handle_scroll(
                    &vp,
                    ev,
                    Instant::now(),
                    ScrollEnv::current(),
                    false,
                );
                cx.notify();
            }))
            .on_pinch(cx.listener(|this, ev: &PinchEvent, window, cx| {
                let vp = this.current_viewport(window);
                let pointer = (ev.position.x.as_f32(), ev.position.y.as_f32());
                this.viewer
                    .pinch(&vp, ev.delta, pointer, ScrollEnv::current().is_linux);
                cx.notify();
            }))
            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
                if ev.click_count() >= 2 {
                    let vp = this.current_viewport(window);
                    let pointer = (ev.position().x.as_f32(), ev.position().y.as_f32());
                    this.viewer.double_click(&vp, pointer);
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.focus.focus(window, cx);
                    let vp = this.current_viewport(window);
                    let pointer = (ev.position.x.as_f32(), ev.position.y.as_f32());
                    this.viewer.drag_start(&vp, pointer);
                    cx.notify();
                }),
            )
            .child(watcher)
            .child(image_box)
            .child(top_drag_strip)
            .children(toolbar)
    }
}
