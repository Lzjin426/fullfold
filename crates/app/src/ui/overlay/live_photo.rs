//! iCloud 照片实况（Live Photo）大图预览浮层：
//! - 纯图形 Live 标识按钮（点击播放 / 停止 / 重试，带统一悬停提示）；
//! - 加载 / 云端离线 / 失败时的温和提示条（可点击重试，静态主图始终保留）；
//! - 原位播放探针：复用原生视频 WebView 管线，舞台矩形避开 Live 按钮与预览控件。

use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::*;

use crate::AppView;
use crate::state::apple_live::AppleLivePhase;
use crate::ui::tooltip::TipPlacement;
use crate::ui::widgets::{TextButtonKind, icon_el, live_motion_icon, text_button, with_icon_tip};

/// 实况原位播放所在预览表面（决定坐标系与控件避让区）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppleLiveSurface {
    /// 空格快看整窗图片浮层（坐标为整窗坐标）。
    QuickLook,
    /// 外部仓库详情工作区画布（坐标为画布容器坐标）。
    Detail,
}

/// 计算实况原位播放矩形 `(x, y, w, h)`：
/// - QuickLook：避开左上 Live 按钮、右上关闭、左右切图与底部缩放胶囊；
/// - Detail：避开画布左右切图按钮与上下边缘。
///
/// 矩形按图片真实比例居中适配，静态主图仍在底层继续显示，播完无闪烁回到主图。
pub(crate) fn apple_live_stage_rect(
    surface: AppleLiveSurface,
    viewport_w: f32,
    viewport_h: f32,
    content_w: f32,
    image_w: u32,
    image_h: u32,
) -> Option<(f32, f32, f32, f32)> {
    if !viewport_w.is_finite()
        || !viewport_h.is_finite()
        || viewport_w <= 0.0
        || viewport_h <= 0.0
        || image_w == 0
        || image_h == 0
    {
        return None;
    }
    let (area_w, area_h, max_w, max_h) = match surface {
        AppleLiveSurface::QuickLook => (
            viewport_w,
            viewport_h,
            (viewport_w - 112.0).max(48.0),
            (viewport_h - 120.0).max(48.0),
        ),
        AppleLiveSurface::Detail => {
            let detail_h = viewport_h.max(300.0);
            let canvas_h = (detail_h - 52.0 - 76.0).max(120.0);
            let canvas_w = content_w.max(240.0);
            (
                canvas_w,
                canvas_h,
                (canvas_w - 96.0).max(48.0),
                (canvas_h - 24.0).max(48.0),
            )
        }
    };
    let (w, h) = crate::ui::video::fit_video_box(image_w, image_h, max_w, max_h);
    let x = ((area_w - w) * 0.5).max(0.0);
    let y = ((area_h - h) * 0.5).max(0.0);
    Some((x, y, w, h))
}

fn live_action_label(phase: &AppleLivePhase) -> &'static str {
    match phase {
        AppleLivePhase::Idle => crate::i18n::t("点击播放实况"),
        AppleLivePhase::Preparing => crate::i18n::t("正在加载实况…"),
        AppleLivePhase::Playing => crate::i18n::t("点击停止实况"),
        AppleLivePhase::CloudOnly | AppleLivePhase::Failed(_) => crate::i18n::t("点击重试实况"),
    }
}

impl AppView {
    /// 空格快看图片浮层左上角的 Live 纯图形标识按钮（非实况照片返回 `None`）。
    pub(crate) fn render_apple_live_button(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.apple_live_preview_image(index)?;
        let phase = self.quiet.apple.live.phase().clone();
        let playing = matches!(phase, AppleLivePhase::Playing);
        let preparing = matches!(phase, AppleLivePhase::Preparing);
        let p = self.palette;
        let key = "ql:apple-live";
        let hover = self.hover_value(key);
        let fg = hsla(0., 0., 1., if preparing { 0.78 } else { 0.96 });
        let shadow = vec![BoxShadow {
            color: hsla(0., 0., 0., 0.28),
            offset: point(px(0.), px(3.)),
            blur_radius: px(12.),
            spread_radius: px(0.),
            inset: false,
        }];
        let button = div()
            .id(key)
            .occlude()
            .absolute()
            .left(px(20.))
            .top(px(20.))
            .w(px(34.))
            .h(px(34.))
            .rounded(px(17.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(if playing {
                crate::palette::mix(p.accent, hsla(0., 0., 1., 1.), 0.14 * hover)
            } else {
                crate::palette::with_alpha(0x16181D, 0.66 + 0.16 * hover)
            })
            .border_1()
            .border_color(if playing {
                hsla(0., 0., 1., 0.52)
            } else {
                hsla(0., 0., 1., 0.22 + 0.16 * hover)
            })
            .shadow(shadow)
            .child(live_motion_icon(20., fg))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter("preview", key);
                } else {
                    this.tip_leave("preview", key);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    this.tip_press("preview", key);
                    cx.stop_propagation();
                }),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.click_apple_live(index, cx);
            }));
        Some(
            with_icon_tip(
                button,
                &p,
                self.active_tip(),
                key,
                TipPlacement::BelowLeft,
                live_action_label(&phase),
                None,
            )
            .into_any_element(),
        )
    }

    /// 详情工作区顶栏里的 Live 标识按钮（非实况照片返回 `None`）。
    pub(crate) fn render_apple_live_toolbar_button(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.apple_live_preview_image(index)?;
        let phase = self.quiet.apple.live.phase().clone();
        let playing = matches!(phase, AppleLivePhase::Playing);
        let p = self.palette;
        let key = "detail:apple-live";
        let hover = self.hover_value(key);
        let button = div()
            .id(key)
            .relative()
            .w(px(28.))
            .h(px(28.))
            .rounded(px(7.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(if playing {
                p.accent_soft
            } else {
                crate::palette::alpha_mul(p.hover, hover)
            })
            .child(live_motion_icon(
                16.,
                if playing { p.accent } else { p.text_secondary },
            ))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter("preview", key);
                } else {
                    this.tip_leave("preview", key);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    this.tip_press("preview", key);
                    cx.stop_propagation();
                }),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.click_apple_live(index, cx);
            }));
        Some(
            with_icon_tip(
                button,
                &p,
                self.active_tip(),
                key,
                TipPlacement::BelowLeft,
                live_action_label(&phase),
                None,
            )
            .into_any_element(),
        )
    }

    /// 预览舞台上的实况原位播放探针与状态提示（非实况或空闲时不渲染）。
    pub(crate) fn render_apple_live_stage(
        &mut self,
        index: usize,
        surface: AppleLiveSurface,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let image = self.apple_live_preview_image(index)?;
        let phase = self.quiet.apple.live.phase().clone();
        if matches!(phase, AppleLivePhase::Idle) {
            return None;
        }
        let mut layer = div()
            .id(format!("apple-live-layer:{index}"))
            .absolute()
            .inset_0()
            .size_full();
        if self.apple_live_playing_video_key(index).is_some()
            && let Some((x, y, w, h)) = apple_live_stage_rect(
                surface,
                self.viewport_w,
                self.viewport_h,
                self.collection.content_w,
                image.width,
                image.height,
            )
        {
            let probe = crate::ui::video::preview_stage::video_probe_canvas(
                self.video.video_rect_probe.clone(),
                self.video.paint_gen,
                window.scale_factor(),
            );
            layer = layer.child(
                div()
                    .id("apple-live-video")
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(w))
                    .h(px(h))
                    .child(probe),
            );
        }
        if let Some(notice) = self.render_apple_live_notice(index, surface, &phase, cx) {
            layer = layer.child(notice);
        }
        Some(layer.into_any_element())
    }

    fn render_apple_live_notice(
        &mut self,
        index: usize,
        surface: AppleLiveSurface,
        phase: &AppleLivePhase,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let p = self.palette;
        let (icon, text, can_retry) = match phase {
            AppleLivePhase::Idle | AppleLivePhase::Playing => return None,
            AppleLivePhase::Preparing => (
                None,
                crate::i18n::t("正在加载实况…").to_string(),
                false,
            ),
            AppleLivePhase::CloudOnly => (
                Some(IconName::Cloud),
                crate::i18n::t("实况视频在 iCloud 云端，联网后可播放").to_string(),
                true,
            ),
            AppleLivePhase::Failed(message) => {
                (Some(IconName::TriangleAlert), message.clone(), true)
            }
        };
        let icon_el_box: AnyElement = match icon {
            Some(icon) => icon_el(icon, 14., hsla(0., 0., 1., 0.92)).into_any_element(),
            None => live_motion_icon(16., hsla(0., 0., 1., 0.92)).into_any_element(),
        };
        let mut pill = h_flex()
            .occlude()
            .gap(px(7.))
            .items_center()
            .h(px(34.))
            .px(px(11.))
            .rounded(px(10.))
            .bg(hsla(0., 0., 0., 0.74))
            .border_1()
            .border_color(hsla(0., 0., 1., 0.16))
            .child(icon_el_box)
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(hsla(0., 0., 1., 0.94))
                    .child(text),
            );
        if can_retry {
            let key = match surface {
                AppleLiveSurface::QuickLook => "ql:apple-live-retry",
                AppleLiveSurface::Detail => "detail:apple-live-retry",
            };
            let hover = self.hover_value(key);
            pill = pill.child(
                text_button(&p, key, TextButtonKind::Secondary, hover)
                    .cursor_pointer()
                    .child(crate::i18n::t("重试"))
                    .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                        this.set_hover_target(key, if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.retry_apple_live(index, cx);
                    })),
            );
        }
        let top = match surface {
            AppleLiveSurface::QuickLook => 58.0,
            AppleLiveSurface::Detail => 12.0,
        };
        Some(
            div()
                .absolute()
                .top(px(top))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(pill),
        )
    }
}
