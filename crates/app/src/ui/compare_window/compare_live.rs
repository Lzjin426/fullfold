//! 独立对照窗实况照片预览：与主图库共用同一实况状态机与原生本地播放宿主，
//! 在静态图当前绘制矩形上原位播放伴生短视频；缩放/平移/关窗/失焦立即收起回静态图。

use gpui_kit::assets::IconName;
use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;

use crate::palette::Palette;
use crate::platform::live_photo::{self, LocalLiveViewEvent};
use crate::state::apple_live::{
    AppleLiveClick, AppleLiveOutcome, AppleLivePhase, AppleLiveReply, LIVE_PLAYBACK_TIMEOUT,
};
use crate::ui::image_viewer::{ImageViewerState, ViewerViewport};
use crate::ui::widgets::{icon_el, live_motion_icon};

use super::CompareWindowView;

/// 对照窗内实况目标键：一个窗口只有一张图，换图会重建窗口。
const COMPARE_LIVE_KEY: &str = "compare-live";

/// 点击 Live 的纯决策：非 macOS 给明确提示；缺伴生视频直接失败；否则回适应态开播。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CompareLiveClickPlan {
    Unsupported,
    MissingCompanion,
    Play,
}

pub(crate) fn compare_live_click_plan(supported: bool, companion_exists: bool) -> CompareLiveClickPlan {
    if !supported {
        CompareLiveClickPlan::Unsupported
    } else if !companion_exists {
        CompareLiveClickPlan::MissingCompanion
    } else {
        CompareLiveClickPlan::Play
    }
}

/// 从任意缩放/平移态点击 Live：先连续回到适应窗口，避免下一帧裁出静默失效。
pub(crate) fn fit_compare_viewer_for_live(
    viewer: &mut ImageViewerState,
    vp: &ViewerViewport,
) -> bool {
    if viewer.is_fit(vp) {
        return false;
    }
    viewer.reset_fit(vp);
    true
}

/// 对照窗静态图当前绘制矩形（与 `render` 中 image_box 同源）。
fn compare_live_rect(view: &CompareWindowView, vp_size: (f32, f32)) -> (f32, f32, f32, f32) {
    let vp = view.viewport_for_size(vp_size);
    let scale = if view.viewer.scale > 0.0 {
        view.viewer.scale
    } else {
        vp.base_scale()
    };
    let (content_w, content_h) = vp.content_size(scale);
    let x = (vp.rect.w - content_w) * 0.5 + view.viewer.pan.0;
    let y = (vp.rect.h - content_h) * 0.5 + view.viewer.pan.1;
    (x, y, content_w, content_h)
}

fn compare_viewer_at_fit(view: &CompareWindowView, vp_size: (f32, f32)) -> bool {
    let vp = view.viewport_for_size(vp_size);
    let scale = if view.viewer.scale > 0.0 {
        view.viewer.scale
    } else {
        vp.base_scale()
    };
    vp.is_at_fit(scale) && view.viewer.pan.0.abs() < 0.5 && view.viewer.pan.1.abs() < 0.5
}

impl CompareWindowView {
    pub(super) fn watch_live_events(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        events: async_channel::Receiver<LocalLiveViewEvent>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(event) = events.recv().await {
                let alive = this.update(cx, |view, cx| match event {
                    LocalLiveViewEvent::Ended { key, generation } => {
                        if view.live_state.finish_playback(&key, generation) {
                            view.live_view.stop();
                            cx.notify();
                        }
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn click_live(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.live_video.clone() else {
            return;
        };
        let plan = compare_live_click_plan(live_photo::supported(), path.is_file());
        if plan == CompareLiveClickPlan::Unsupported {
            if let AppleLiveClick::Request { generation } =
                self.live_state.click(COMPARE_LIVE_KEY, true)
            {
                let message = crate::i18n::t("当前平台不支持实况照片播放").to_string();
                let _ = self.live_state.apply_result(
                    COMPARE_LIVE_KEY,
                    generation,
                    AppleLiveOutcome::Failed(message),
                    true,
                );
            }
            self.live_view.stop();
            cx.notify();
            return;
        }
        match self.live_state.click(COMPARE_LIVE_KEY, true) {
            AppleLiveClick::Blocked => {}
            AppleLiveClick::Stopped => {
                self.live_view.stop();
                cx.notify();
            }
            AppleLiveClick::Request { generation } => {
                match plan {
                    CompareLiveClickPlan::MissingCompanion => {
                        let message = crate::i18n::t("实况伴生视频缺失").to_string();
                        let _ = self.live_state.apply_result(
                            COMPARE_LIVE_KEY,
                            generation,
                            AppleLiveOutcome::Failed(message),
                            true,
                        );
                        self.live_view.stop();
                    }
                    CompareLiveClickPlan::Play => {
                        let vp = self.current_viewport(window);
                        fit_compare_viewer_for_live(&mut self.viewer, &vp);
                    }
                    CompareLiveClickPlan::Unsupported => {}
                }
                cx.notify();
            }
        }
    }

    fn arm_live_playback_timeout(&self, generation: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(LIVE_PLAYBACK_TIMEOUT)
                .await;
            let _ = this.update(cx, |view, cx| {
                let message = crate::i18n::t("实况播放超时，请重试").to_string();
                if view
                    .live_state
                    .fail_playing(COMPARE_LIVE_KEY, generation, message)
                {
                    view.live_view.stop();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// 渲染前同步实况原生播放层，保证与静态图同帧同矩形；缩放/平移立即收起。
    pub(super) fn sync_live(
        &mut self,
        vp_size: (f32, f32),
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        match self.live_state.phase().clone() {
            AppleLivePhase::Preparing => {
                let Some(path) = self.live_video.clone() else {
                    self.stop_live();
                    return;
                };
                if !compare_viewer_at_fit(self, vp_size) {
                    let vp = self.viewport_for_size(vp_size);
                    fit_compare_viewer_for_live(&mut self.viewer, &vp);
                }
                let generation = self.live_state.generation();
                // 防御性不变量：只有点击产生的同目标、同代次 Preparing 态允许起播。
                if !self.live_state.is_preparing_for(COMPARE_LIVE_KEY, generation) {
                    self.stop_live();
                    return;
                }
                if !path.is_file() {
                    let message = crate::i18n::t("实况伴生视频缺失").to_string();
                    let _ = self.live_state.apply_result(
                        COMPARE_LIVE_KEY,
                        generation,
                        AppleLiveOutcome::Failed(message),
                        true,
                    );
                    self.live_view.stop();
                    return;
                }
                let rect = compare_live_rect(self, vp_size);
                match self.live_view.play(
                    COMPARE_LIVE_KEY,
                    generation,
                    &path,
                    rect,
                    0.0,
                    self.live_muted,
                    self.live_volume,
                    window,
                ) {
                    Ok(()) => {
                        let reply = self.live_state.apply_result(
                            COMPARE_LIVE_KEY,
                            generation,
                            AppleLiveOutcome::Ready,
                            true,
                        );
                        if !matches!(reply, AppleLiveReply::Playing) {
                            self.live_view.stop();
                        } else {
                            self.arm_live_playback_timeout(generation, cx);
                        }
                    }
                    Err(message) => {
                        let _ = self.live_state.apply_result(
                            COMPARE_LIVE_KEY,
                            generation,
                            AppleLiveOutcome::Failed(message),
                            true,
                        );
                        self.live_view.stop();
                    }
                }
            }
            AppleLivePhase::Playing => {
                let generation = self.live_state.generation();
                if !self.live_state.is_playing_for_generation(COMPARE_LIVE_KEY, generation)
                    || !compare_viewer_at_fit(self, vp_size)
                {
                    self.stop_live();
                    return;
                }
                if !self.live_view.is_active() {
                    if self.live_state.finish_playback(COMPARE_LIVE_KEY, generation) {
                        self.live_view.stop();
                    }
                    return;
                }
                let rect = compare_live_rect(self, vp_size);
                self.live_view.sync(true, Some(rect), 0.0, window);
            }
            AppleLivePhase::Idle | AppleLivePhase::CloudOnly | AppleLivePhase::Failed(_) => {
                self.live_view.sync(false, None, 0.0, window);
            }
        }
    }

    pub(super) fn stop_live(&mut self) {
        self.live_state.reset();
        self.live_view.stop();
    }

    pub(super) fn render_live_button(
        &mut self,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.live_video.as_ref()?;
        let phase = self.live_state.phase();
        let playing = matches!(phase, AppleLivePhase::Playing);
        let preparing = matches!(phase, AppleLivePhase::Preparing);
        let fg = hsla(0., 0., 1., if preparing { 0.78 } else { 0.96 });
        let bg = if playing {
            crate::palette::mix(p.accent, hsla(0., 0., 1., 1.), 0.14)
        } else {
            crate::palette::with_alpha(0x16181D, 0.66)
        };
        let button = div()
            .id("compare:live")
            .occlude()
            .absolute()
            .left(px(10.))
            .top(px(10.))
            .w(px(34.))
            .h(px(34.))
            .rounded(px(17.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(bg)
            .border_1()
            .border_color(hsla(0., 0., 1., 0.22))
            .child(live_motion_icon(20., fg))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.click_live(window, cx);
            }));
        Some(button.into_any_element())
    }

    pub(super) fn render_live_notice(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let phase = self.live_state.phase().clone();
        let (text, can_retry, icon) = match phase {
            AppleLivePhase::Idle | AppleLivePhase::Playing => return None,
            AppleLivePhase::Preparing => (
                crate::i18n::t("正在加载实况…").to_string(),
                false,
                None,
            ),
            AppleLivePhase::CloudOnly => (
                crate::i18n::t("实况照片在 iCloud 云端，联网后可播放").to_string(),
                true,
                Some(IconName::Cloud),
            ),
            AppleLivePhase::Failed(message) => (message, true, Some(IconName::TriangleAlert)),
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
            pill = pill.child(
                div()
                    .id("compare:live-retry")
                    .cursor_pointer()
                    .rounded(px(6.))
                    .px(px(6.))
                    .text_size(px(11.5))
                    .text_color(hsla(0., 0., 1., 0.94))
                    .child(crate::i18n::t("重试"))
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        this.click_live(window, cx);
                    })),
            );
        }
        Some(
            div()
                .absolute()
                .top(px(52.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(pill)
                .into_any_element(),
        )
    }
}
