//! 独立单图对照窗视图：纯净画布 + 悬停右上角微浮胶囊 + 左下缩放角标 + 与主界面一致的看图交互。

use gpui_kit::assets::IconName;
use gpui_kit::component::{Theme, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use web_time::Instant;

use crate::platform::compare_window::DragPreview;
use crate::motion::{Curve, FADE_IN_MS, FADE_OUT_MS, Tween};
use crate::palette::{self, Palette, RADIUS_PILL, alpha_mul};
use crate::ui::image_viewer::{ImageViewerState, ScrollEnv, ViewerRect, ViewerViewport};
use crate::ui::widgets::{
    asset_img, compare_capsule_shadow, compare_pin_dot_shadow, icon_el,
};
use crate::{PreviewAssetState, underlay_visible};

#[path = "compare_live.rs"]
pub(crate) mod compare_live;

use super::logic::{
    COMPARE_CAPSULE_BTN_H, COMPARE_CAPSULE_BTN_PAD_X, COMPARE_CAPSULE_GAP, COMPARE_CAPSULE_H,
    COMPARE_CAPSULE_PAD, COMPARE_DRAG_STRIP_H, COMPARE_OVERLAY_INSET, COMPARE_PIN_DOT_SIZE,
    compare_controls_target, compare_pin_dot_opacity, compare_pin_toggled,
};

/// 打开对照窗时传入的初始内容。
pub(crate) struct CompareWindowSpec {
    pub dims: Option<(u32, u32)>,
    pub asset: PreviewAssetState,
    pub arrival: Option<DragPreview>,
    /// 实况照片伴生短视频本地路径；普通图片为 `None`。
    pub live_video: Option<std::path::PathBuf>,
    /// 实况伴生视频播放音频设置（打开对照窗时快照全局静音/音量）。
    pub live_muted: bool,
    pub live_volume: f32,
    /// Apple / iCloud 照片来源的独立加载身份与初始状态。
    pub apple: Option<super::apple::CompareAppleView>,
}

/// 独立单图对照窗的视图实体。
pub(crate) struct CompareWindowView {
    dims: Option<(u32, u32)>,
    asset: PreviewAssetState,
    arrival: Option<(DragPreview, Instant)>,
    arrival_thumb: Option<std::path::PathBuf>,
    arrival_waiting: bool,
    arrival_failed: bool,
    viewer: ImageViewerState,
    pinned: bool,
    image_cache: Entity<crate::image_cache::BudgetedImageCache>,
    live_video: Option<std::path::PathBuf>,
    live_muted: bool,
    live_volume: f32,
    live_state: crate::state::apple_live::LivePhotoState,
    live_view: crate::platform::live_photo::LocalLiveVideoView,
    focus: FocusHandle,
    /// 指针位于窗口内（由窗口级鼠标事件驱动）：进入任意位置即显现胶囊与缩放角标。
    window_hovered: bool,
    controls_target: f32,
    controls_tween: Tween,
    hovered: Option<&'static str>,
    _active_sub: Option<Subscription>,
    /// Apple / iCloud 照片来源的加载状态与重试入口。
    apple: Option<super::apple::CompareAppleView>,
}

#[path = "view_apple.rs"]
mod view_apple;
#[path = "checkerboard_toggle.rs"]
mod checkerboard_toggle;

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
            let active = window.is_window_active();
            if active {
                this.focus.focus(window, cx);
            } else {
                this.window_hovered = false;
                this.hovered = None;
                this.stop_live();
                this.sync_controls(cx);
            }
            if crate::ui::compare_window::apple::compare_activation_should_recheck_apple(
                active,
                this.apple.is_some(),
            ) && let Some(apple) = &this.apple
            {
                let app = apple.app.clone();
                // 异步延后触发：避免在对照窗激活回调内同步更新自身窗口；主窗已关则由弱引用安全失败。
                cx.spawn(async move |_view, cx| {
                    let _ = app.update(cx, |app, cx| app.recheck_apple_photos_on_activation(cx));
                })
                .detach();
            }
        });
        let image_cache = cx.new(|_| {
            crate::image_cache::BudgetedImageCache::new(crate::image_cache::IMAGE_BUDGET_BYTES)
        });
        let arrival_thumb = spec.arrival.as_ref().and_then(|preview| preview.attach_arrival(window));
        let arrival_waiting = spec.arrival.is_some();
        let apple = spec.apple;
        let live_view = crate::platform::live_photo::LocalLiveVideoView::new();
        let live_events = live_view.events();
        let view = Self {
            dims: spec.dims,
            asset: spec.asset,
            arrival: spec.arrival.map(|preview| (preview, Instant::now())),
            arrival_thumb,
            arrival_waiting,
            arrival_failed: false,
            viewer: ImageViewerState::new(),
            pinned: false,
            image_cache,
            live_video: spec.live_video,
            live_muted: spec.live_muted,
            live_volume: spec.live_volume.clamp(0.0, 1.0),
            live_state: Default::default(),
            live_view,
            focus,
            window_hovered: false,
            controls_target: 0.0,
            controls_tween: Tween::new(0.0),
            hovered: None,
            _active_sub: Some(active_sub),
            apple,
        };
        view.watch_live_events(window, cx, live_events);
        view
    }

    pub(crate) fn set_asset(&mut self, asset: PreviewAssetState) {
        if self.arrival_failed {
            self.arrival_waiting = true;
            self.arrival_failed = false;
        }
        self.asset = asset;
    }

    /// 真正调用平台置顶 API 并同步按钮状态。
    pub(crate) fn apply_pin(&mut self, pinned: bool, window: &mut Window, cx: &mut Context<Self>) {
        let applied = crate::platform::compare_window::set_always_on_top(window, pinned);
        if applied {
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

    /// 悬停控件显隐目标切换：指针进入窗口任意位置即柔和浮现，移出窗口淡淡隐藏。
    fn sync_controls(&mut self, cx: &mut Context<Self>) {
        let target = compare_controls_target(self.window_hovered);
        if (self.controls_target - target).abs() < 0.001 {
            return;
        }
        self.controls_target = target;
        let duration = if target > 0.5 {
            FADE_IN_MS
        } else {
            FADE_OUT_MS
        };
        self.controls_tween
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
        let hot_changed = self.window_hovered != hovered;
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
            self.sync_controls(cx);
        }
        if changed {
            cx.notify();
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel_apple_load();
        self.stop_live();
        window.remove_window();
        cx.notify();
    }

    fn handle_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev.is_held {
            return;
        }
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;
        let platform = crate::platform::caps();
        let overrides = crate::keymap::current_overrides();
        match crate::keymap::window_command(
            key,
            crate::keymap::KeyMods::from_gpui(mods),
            platform,
            &overrides,
        ) {
            Some("window.minimize") => {
                window.minimize_window();
                cx.stop_propagation();
                return;
            }
            Some("window.fullscreen") => {
                window.toggle_fullscreen();
                cx.stop_propagation();
                return;
            }
            Some("window.close")
                if !platform.is_windows || overrides.contains_key("window.close") =>
            {
                self.close(window, cx);
                cx.stop_propagation();
                return;
            }
            _ => {}
        }
    }

    fn finish_arrival(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.arrival_waiting && self.arrival.is_none() {
            return;
        }
        let image_ready = |path: &std::path::Path, window: &mut Window, cx: &mut Context<Self>| {
            self.image_cache.update(cx, |cache, cx| {
                cache.load(&Resource::from(path.to_path_buf()), window, cx)
                    .map(|loaded| loaded.is_ok())
            })
        };
        let original_ready = match &self.asset {
            PreviewAssetState::Ready { path, .. } => image_ready(path, window, cx),
            PreviewAssetState::Underlay(_) | PreviewAssetState::Loading => None,
            _ => Some(true),
        };
        match original_ready {
            Some(true) => {
                self.arrival_waiting = false;
                self.arrival_failed = false;
                self.arrival_thumb = None;
            }
            Some(false) => {
                self.arrival_waiting = false;
                self.arrival_failed = true;
            }
            None => {}
        }
        let Some((_, started)) = &self.arrival else {
            return;
        };
        let thumbnail_ready = self.arrival_thumb.as_deref()
            .is_some_and(|path| image_ready(path, window, cx) == Some(true));
        if original_ready.is_some() || thumbnail_ready || started.elapsed().as_millis() >= 400 {
            // This frame presents the image, or the in-window loading surface, before the child is removed.
            let arrival = self.arrival.take();
            window.on_next_frame(move |_, _| drop(arrival));
        } else {
            window.request_animation_frame();
        }
    }

    fn render_image_state(&self, p: &Palette, cx: &mut Context<Self>) -> Div {
        if self.apple.is_some() {
            return self.render_apple_image_state(p, cx);
        }
        self.render_plain_image_state(p)
    }

    fn render_plain_image_state(&self, p: &Palette) -> Div {
        if self.arrival_waiting || self.arrival_failed {
            let message = if self.arrival_failed {
                crate::i18n::t("图片加载失败")
            } else {
                crate::i18n::t("正在加载原图…")
            };
            return div().relative().size_full().bg(p.subtle).child(
                v_flex().absolute().inset_0().items_center().justify_center().child(
                    div().text_size(px(12.5)).text_color(p.text_tertiary)
                        .child(message),
                ),
            ).children(self.arrival_thumb.as_ref().map(|path| {
                asset_img(path).absolute().inset_0().size_full()
                    .object_fit(ObjectFit::Contain).image_cache(&self.image_cache)
            }));
        }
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
            PreviewAssetState::Underlay(path) => div()
                .relative()
                .size_full()
                .child(
                    asset_img(path)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Contain)
                        .image_cache(&self.image_cache),
                ),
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

    fn capsule_icon_button(key: &'static str, hovered: bool, p: &Palette) -> Stateful<Div> {
        div()
            .id(key)
            .flex_shrink_0()
            .w(px(COMPARE_CAPSULE_BTN_H))
            .h(px(COMPARE_CAPSULE_BTN_H))
            .rounded(px(RADIUS_PILL))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(alpha_mul(p.hover, if hovered { 1.0 } else { 0.0 }))
    }

    fn render_capsule(
        &mut self,
        p: &Palette,
        alpha: f32,
        vp: &ViewerViewport,
        cx: &mut Context<Self>,
    ) -> Div {
        let hover = self.hovered;

        // 窗口置顶：使用轻量选中底。
        let pin_hovered = hover == Some("compare:pin");
        let pin_fg = if self.pinned { p.accent } else { p.text };
        let pin_btn = Self::capsule_icon_button("compare:pin", pin_hovered && !self.pinned, p)
            .when(self.pinned, |d| d.bg(p.accent_soft))
            .child(icon_el(IconName::Pin, 13.5, pin_fg))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.hovered = if *h { Some("compare:pin") } else { None };
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.toggle_pin(window, cx);
            }));

        let fit_active = self.viewer.is_fit(vp);
        let fit_hovered = hover == Some("compare:fit");
        let fit_btn = div()
            .id("compare:fit")
            .flex_shrink_0()
            .h(px(COMPARE_CAPSULE_BTN_H))
            .px(px(COMPARE_CAPSULE_BTN_PAD_X))
            .rounded(px(RADIUS_PILL))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(if fit_active {
                p.active
            } else {
                alpha_mul(p.hover, if fit_hovered { 1.0 } else { 0.0 })
            })
            .child(
                div()
                    .text_size(px(11.5))
                    .font_weight(if fit_active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(p.text)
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
        let actual_hovered = hover == Some("compare:actual");
        let actual_btn = div()
            .id("compare:actual")
            .flex_shrink_0()
            .h(px(COMPARE_CAPSULE_BTN_H))
            .px(px(COMPARE_CAPSULE_BTN_PAD_X))
            .rounded(px(RADIUS_PILL))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(if actual_active {
                p.active
            } else {
                alpha_mul(p.hover, if actual_hovered { 1.0 } else { 0.0 })
            })
            .child(
                div()
                    .text_size(px(11.5))
                    .font_weight(if actual_active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(p.text)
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

        let toggle_btn = self.render_checkerboard_toggle(p, cx);

        let close_hovered = hover == Some("compare:close");
        let close_btn = Self::capsule_icon_button("compare:close", close_hovered, p)
            .when(close_hovered, |d| d.bg(alpha_mul(p.danger, 0.14)))
            .child(icon_el(
                IconName::X,
                14.,
                if close_hovered { p.danger } else { p.text },
            ))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.hovered = if *h { Some("compare:close") } else { None };
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.close(window, cx);
            }));

        h_flex()
            .absolute()
            .top(px(COMPARE_OVERLAY_INSET))
            .right(px(COMPARE_OVERLAY_INSET))
            .h(px(COMPARE_CAPSULE_H))
            .p(px(COMPARE_CAPSULE_PAD))
            .gap(px(COMPARE_CAPSULE_GAP))
            .items_center()
            .rounded(px(RADIUS_PILL))
            .bg(palette::compare_capsule_bg(p.is_dark))
            .border_1()
            .border_color(palette::compare_capsule_border(p.is_dark))
            .shadow(compare_capsule_shadow(p.is_dark))
            .occlude()
            .opacity(alpha)
            .child(pin_btn)
            .child(fit_btn)
            .child(actual_btn)
            .children(toggle_btn)
            .child(close_btn)
    }

    /// 左下角轻量缩放百分比角标：悬停时柔和显现，绝不占顶部空间。
    fn render_zoom_chip(&self, p: &Palette, alpha: f32, zoom_text: String) -> Div {
        div()
            .absolute()
            .left(px(COMPARE_OVERLAY_INSET))
            .bottom(px(COMPARE_OVERLAY_INSET))
            .px(px(8.))
            .py(px(3.))
            .rounded(px(RADIUS_PILL))
            .bg(palette::compare_zoom_chip_bg(p.is_dark))
            .border_1()
            .border_color(palette::compare_zoom_chip_border(p.is_dark))
            .text_size(px(11.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.text_secondary)
            .opacity(alpha)
            .child(zoom_text)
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
                        view.window_hovered = false;
                        view.hovered = None;
                        view.sync_controls(cx);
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
        self.finish_arrival(window, cx);
        // 指针离开窗口（平台坐标兜底，避免 HTCAPTION 区误报）时立即开始胶囊淡出。
        if !crate::platform::compare_window::pointer_inside_window(window)
            && self.window_hovered
        {
            self.window_hovered = false;
            self.hovered = None;
            if self.controls_target > 0.5 {
                self.controls_target = 0.0;
                self.controls_tween
                    .retarget(0.0, FADE_OUT_MS, Curve::EaseOut, Instant::now());
            }
        }
        let size = window.viewport_size();
        let vp_size = (size.width.as_f32(), size.height.as_f32());
        self.sync_live(vp_size, window, cx);
        let live_button = self.render_live_button(&p, cx);
        let live_notice = self.render_live_notice(cx);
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
        let controls_alpha = self.controls_tween.value(now).clamp(0.0, 1.0);
        if !self.controls_tween.done(now) {
            window.request_animation_frame();
        }
        let capsule = (controls_alpha > 0.01)
            .then(|| self.render_capsule(&p, controls_alpha, &vp, cx));
        let zoom_chip = (controls_alpha > 0.01)
            .then(|| self.render_zoom_chip(&p, controls_alpha, zoom_text));
        let pin_dot_alpha = compare_pin_dot_opacity(self.pinned, controls_alpha);
        let pin_dot = (pin_dot_alpha > 0.01).then(|| {
            div()
                .absolute()
                .top(px(COMPARE_OVERLAY_INSET))
                .right(px(COMPARE_OVERLAY_INSET))
                .w(px(COMPARE_PIN_DOT_SIZE))
                .h(px(COMPARE_PIN_DOT_SIZE))
                .rounded(px(COMPARE_PIN_DOT_SIZE * 0.5))
                .bg(p.accent)
                .shadow(compare_pin_dot_shadow(&p))
                .opacity(pin_dot_alpha)
        });

        let image_transparent =
            crate::transparency::preview_asset_has_transparency(&self.asset);
        let checkerboard_dark = self.viewer.checkerboard_is_dark(p.is_dark);
        let image_box = div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(content_w))
            .h(px(content_h))
            .when(image_transparent, |d| {
                d.child(crate::ui::widgets::checkerboard_backdrop(checkerboard_dark, 0.0))
            })
            .child(self.render_image_state(&p, cx))
            .when(image_transparent, |d| {
                d.child(crate::ui::widgets::checkerboard_edge_overlay(checkerboard_dark, 0.0))
            });

        // 顶部透明拖拽热区：去掉通栏顶条后仍可按住窗口顶部自由拖动整窗。
        let top_drag_strip = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(COMPARE_DRAG_STRIP_H))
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
            .children(live_notice)
            .children(pin_dot)
            .children(capsule)
            .children(zoom_chip)
            .children(live_button.map(|b| h_flex().absolute()
                .bottom(px(COMPARE_OVERLAY_INSET)).right(px(COMPARE_OVERLAY_INSET))
                .child(crate::ui::shared::pill::media_capsule().child(b))))
    }
}
