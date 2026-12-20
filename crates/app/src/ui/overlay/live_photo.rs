//! iCloud 照片实况（Live Photo）大图预览浮层：
//! - 纯图形 Live 标识按钮（点击播放 / 停止 / 重试，带统一悬停提示）；
//! - 加载 / 云端离线 / 失败时的温和提示条（可点击重试，静态主图始终保留）；
//! - 播放由系统 `PHLivePhotoView` 原生子视图原位呈现，浮层只保留状态提示。

use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::*;

use crate::AppView;
use crate::state::apple_live::AppleLivePhase;
use crate::ui::tooltip::TipPlacement;
use crate::ui::widgets::{TextButtonKind, icon_el, live_motion_icon, text_button, with_icon_tip};

/// 实况提示条所在预览表面（决定提示条纵向位置）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppleLiveSurface {
    /// 空格快看整窗图片浮层（坐标为整窗坐标）。
    QuickLook,
    /// 外部仓库详情工作区画布（坐标为画布容器坐标）。
    Detail,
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

    /// 预览舞台上的实况加载 / 云端 / 失败提示（空闲与原生播放中不渲染）。
    pub(crate) fn render_apple_live_stage(
        &mut self,
        index: usize,
        surface: AppleLiveSurface,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.apple_live_preview_image(index)?;
        let phase = self.quiet.apple.live.phase().clone();
        if matches!(
            phase,
            AppleLivePhase::Idle | AppleLivePhase::Playing
        ) {
            return None;
        }
        let notice = self.render_apple_live_notice(index, surface, &phase, cx)?;
        Some(
            div()
                .id(format!("apple-live-layer:{index}"))
                .absolute()
                .inset_0()
                .size_full()
                .child(notice)
                .into_any_element(),
        )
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
                crate::i18n::t("实况照片在 iCloud 云端，联网后可播放").to_string(),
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
                    .h(px(24.))
                    .px(px(8.))
                    .rounded(px(crate::palette::concentric_radius(10.0, 5.0)))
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
