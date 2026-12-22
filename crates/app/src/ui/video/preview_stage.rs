//! 预览层（QuickLook / Detail）的视频舞台与 Apple 图片状态浮层。
//!
//! 复用阅读器同一套原生 WebView 播放器：舞台只负责海报、时长角标、播放入口与
//! 克制的 iCloud 下载圆环 / 离线提示，并每帧上报视频矩形探针供原生子窗口贴合。

use std::f32::consts::TAU;

use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use crate::AppView;
use crate::platform::webview::VideoViewportProbe;
use crate::ui::widgets::{TextButtonKind, icon_el, text_button};
use crate::ui::video::fit_video_box;

/// 原生视频舞台几何探针：把当前元素 bounds 写回共享探针供独立 WebView 贴合，
/// 首帧或尺寸变化时请求下一帧（预览视频舞台与实况原位播放共用）。
pub(crate) fn video_probe_canvas(
    probe_sink: std::rc::Rc<std::cell::Cell<VideoViewportProbe>>,
    paint_gen: u64,
    scale: f32,
) -> impl IntoElement {
    canvas(
        move |bounds, window, _cx| {
            let prev = probe_sink.get();
            let next = VideoViewportProbe {
                origin: (bounds.origin.x.as_f32(), bounds.origin.y.as_f32()),
                size: (bounds.size.width.as_f32(), bounds.size.height.as_f32()),
                scale,
                paint_gen,
            };
            let changed = prev.origin != next.origin
                || prev.size != next.size
                || prev.scale != next.scale
                || prev.paint_gen == 0;
            probe_sink.set(next);
            if changed {
                window.request_animation_frame();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .inset_0()
    .size_full()
}

fn ring_progress(arc_color: Hsla, track_color: Hsla) -> AnyElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _cx| {
            let cx = bounds.origin.x.as_f32() + bounds.size.width.as_f32() * 0.5;
            let cy = bounds.origin.y.as_f32() + bounds.size.height.as_f32() * 0.5;
            let r = (bounds.size.width.as_f32().min(bounds.size.height.as_f32()) * 0.5 - 2.5)
                .max(6.0);
            let steps = 48usize;
            let mut track = PathBuilder::stroke(px(2.5));
            for i in 0..=steps {
                let a = (i as f32 / steps as f32) * TAU - std::f32::consts::FRAC_PI_2;
                let pt = point(px(cx + r * a.cos()), px(cy + r * a.sin()));
                if i == 0 {
                    track.move_to(pt);
                } else {
                    track.line_to(pt);
                }
            }
            if let Ok(path) = track.build() {
                window.paint_path(path, track_color);
            }
            // 克制的不定进度弧：约 70% 圆周，无旋转动画，避免视觉噪音。
            let frac = 0.70f32;
            let arc_steps = ((steps as f32 * frac).ceil() as usize).max(2);
            let mut arc = PathBuilder::stroke(px(2.5));
            for i in 0..=arc_steps {
                let t = (i as f32 / arc_steps as f32) * frac;
                let a = t * TAU - std::f32::consts::FRAC_PI_2;
                let pt = point(px(cx + r * a.cos()), px(cy + r * a.sin()));
                if i == 0 {
                    arc.move_to(pt);
                } else {
                    arc.line_to(pt);
                }
            }
            if let Ok(path) = arc.build() {
                window.paint_path(path, arc_color);
            }
        },
    )
    .absolute()
    .inset_0()
    .size_full()
    .into_any_element()
}

impl AppView {
    /// 预览层视频舞台（非视频时返回空占位）。
    pub(crate) fn render_preview_video_stage(
        &mut self,
        index: usize,
        avail_w: f32,
        avail_h: f32,
        top_inset: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(ui) = self.preview_video_ui(index) else {
            return div().size_full().into_any_element();
        };
        let p = self.palette;
        let stage_bg = if p.is_dark {
            crate::palette::mix(p.canvas, p.raised, 0.55)
        } else {
            p.canvas
        };
        let webview_failed = if ui.active {
            match self.snapshot_webview.state() {
                crate::snapshot_webview::SnapshotState::Failed(message) => Some(message),
                _ => None,
            }
        } else {
            None
        };
        let effective_error = ui.error.clone().or(webview_failed);
        let note_target = self.preview_media_note_target(index);
        // 仅主图库快看的宿主时间轴分支渲染唯一控制条；其它来源/详情/关闭中继续原生 controls 兜底。
        let show_host_bar = ui.active
            && effective_error.is_none()
            && note_target.is_some()
            && self.quicklook_video_uses_host_timeline();
        let bar_space = if show_host_bar { 46.0 } else { 0.0 };
        let top_inset = top_inset.clamp(0.0, (avail_h - 60.0).max(0.0));
        let (box_w, box_h) = fit_video_box(
            ui.width,
            ui.height,
            avail_w,
            (avail_h - top_inset - bar_space).max(60.0),
            window.scale_factor(),
        );
        let duration_text = fullfold_core::quiet_gallery::format_duration_ms(ui.duration_ms)
            .unwrap_or_else(|| crate::i18n::t("视频").to_string());

        // 视频承载面统一方角：与原生 WebView 同策略，避免圆角壳 / 直角层错配。
        let mut stage = div()
            .id(format!("pv-stage:{}", ui.key))
            .relative()
            .w(px(box_w))
            .h(px(box_h))
            .overflow_hidden()
            .bg(stage_bg)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        if let Some(poster) = ui.poster.clone() {
            stage = stage.child(
                img(poster.as_path())
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .image_cache(&self.library.reader_image_cache),
            );
        }

        if ui.active && effective_error.is_none() && crate::snapshot_webview::video_webview_supported() {
            stage = stage.child(video_probe_canvas(
                self.video.video_rect_probe.clone(),
                self.video.paint_gen,
                window.scale_factor(),
            ));
            match self.snapshot_webview.state() {
                crate::snapshot_webview::SnapshotState::Ready => {}
                _ => {
                    stage = stage.child(
                        div()
                            .absolute()
                            .left(px(10.))
                            .bottom(px(10.))
                            .h(px(24.))
                            .px(px(9.))
                            .rounded(px(7.))
                            .bg(hsla(0., 0., 0., 0.55))
                            .flex()
                            .items_center()
                            .text_size(px(11.))
                            .text_color(hsla(0., 0., 1., 0.9))
                            .child(crate::i18n::t("正在准备播放器…")),
                    );
                }
            }
        } else if ui.preparing {
            let cloud_ring = div()
                .relative()
                .w(px(52.))
                .h(px(52.))
                .rounded(px(26.))
                .bg(hsla(0., 0., 0., 0.42))
                .child(ring_progress(
                    hsla(0., 0., 1., 0.94),
                    hsla(0., 0., 1., 0.24),
                ))
                .child(
                    div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon_el(IconName::Cloud, 18., hsla(0., 0., 1., 0.94))),
                );
            stage = stage.child(
                v_flex()
                    .absolute()
                    .inset_0()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .child(cloud_ring)
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(hsla(0., 0., 1., 0.86))
                            .child(crate::i18n::t("正在从 iCloud 下载视频…")),
                    ),
            );
        } else if ui.offline {
            let retry_hover = self.hover_value("pv:video-retry");
            let retry = text_button(&p, "pv:video-retry", TextButtonKind::Secondary, retry_hover)
                .cursor_pointer()
                .child(crate::i18n::t("重试"))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("pv:video-retry", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.retry_apple_video(cx);
                }));
            stage = stage.child(
                v_flex()
                    .absolute()
                    .inset_0()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .px(px(18.))
                    .child(icon_el(IconName::Cloud, 26., hsla(0., 0., 1., 0.88)))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(hsla(0., 0., 1., 0.94))
                            .text_center()
                            .child(crate::i18n::t(crate::app::CLOUD_OFFLINE_MESSAGE)),
                    )
                    .child(retry),
            );
        } else if let Some(error) = effective_error {
            let retry_hover = self.hover_value("pv:video-reload");
            let mut retry = text_button(
                &p,
                "pv:video-reload",
                TextButtonKind::Secondary,
                retry_hover,
            )
            .cursor_pointer()
            .child(crate::i18n::t("重试"))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("pv:video-reload", if *h { 1. } else { 0. });
                cx.notify();
            }));
            if ui.is_apple {
                retry = retry.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.retry_apple_video(cx);
                }));
            } else {
                retry = retry.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.stop_standalone_playback();
                    this.prepare_preview_media(index);
                    cx.notify();
                }));
            }
            stage = stage.child(
                v_flex()
                    .absolute()
                    .inset_0()
                    .items_center()
                    .justify_center()
                    .gap(px(8.))
                    .px(px(18.))
                    .child(icon_el(IconName::TriangleAlert, 24., hsla(0., 0., 1., 0.86)))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(hsla(0., 0., 1., 0.92))
                            .text_center()
                            .child(error),
                    )
                    .child(retry),
            );
        } else {
            let play_hover = self.hover_value("pv:video-play");
            stage = stage.child(
                div()
                    .id("pv:video-play")
                    .w(px(56.))
                    .h(px(56.))
                    .rounded(px(28.))
                    .bg(hsla(0., 0., 0., 0.52 + 0.12 * play_hover))
                    .border_1()
                    .border_color(hsla(0., 0., 1., 0.42))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::Play, 24., hsla(0., 0., 1., 0.96)))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("pv:video-play", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.prepare_preview_media(index);
                        cx.notify();
                    })),
            );
        }

        // 左上角播放指示 + 时长角标。
        stage = stage.child(
            div()
                .absolute()
                .left(px(10.))
                .top(px(10.))
                .h(px(22.))
                .px(px(8.))
                .rounded(px(7.))
                .bg(hsla(0., 0., 0., 0.62))
                .flex()
                .items_center()
                .gap(px(5.))
                .child(icon_el(IconName::Play, 11., hsla(0., 0., 1., 0.96)))
                .child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(0., 0., 1., 0.96))
                        .child(duration_text),
                ),
        );

        let mut out = v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .pt(px(top_inset));
        if show_host_bar && let Some(target) = note_target {
            let notes = self.media_notes_video_bar_model(
                &target,
                485.0_f32.min((avail_w - 16.0).max(220.0)),
                ui.duration_ms,
            );
            let bar = crate::ui::video::inline_chrome::render_video_host_bar(
                p,
                crate::ui::video::inline_chrome::VideoHostBarModel {
                    notes,
                    item_id: target.item_id().to_string(),
                    video_id: target.video_id().unwrap_or("v0").to_string(),
                    id_prefix: format!("pvbar:{:?}", target),
                    ready: true,
                    active: true,
                    in_lightbox: false,
                    supported: true,
                    show_maximize: false,
                    muted: self.settings.video_muted,
                    volume: self.settings.video_volume,
                    skin: crate::ui::video::inline_chrome::VideoBarSkin::Floating,
                    bar_bounds: self.media_notes.bar_bounds.clone(),
                    rail_bounds: self.media_notes.rail_bounds.clone(),
                },
                cx.weak_entity(),
            );
            out = out.gap(px(8.)).child(stage).child(bar);
        } else {
            out = out.child(stage);
        }
        out.into_any_element()
    }

    /// Apple 图片预览的加载 / 离线 / 失败浮层（可重试）。
    pub(crate) fn preview_apple_image_notice_overlay(
        &mut self,
        index: usize,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let notice = self.preview_image_notice(index)?;
        let p = self.palette;
        let (icon, text, can_retry) = match notice {
            crate::app::PreviewImageNotice::Loading => (
                IconName::Cloud,
                crate::i18n::t("正在加载高清预览…").to_string(),
                false,
            ),
            crate::app::PreviewImageNotice::CloudOffline => (
                IconName::Cloud,
                crate::i18n::t(crate::app::CLOUD_OFFLINE_MESSAGE).to_string(),
                true,
            ),
            crate::app::PreviewImageNotice::Failed(message) => {
                (IconName::TriangleAlert, message, true)
            }
        };
        let mut pill = h_flex()
            .gap(px(7.))
            .items_center()
            .px(px(11.))
            .h(px(34.))
            .rounded(px(10.))
            .bg(hsla(0., 0., 0., 0.74))
            .border_1()
            .border_color(hsla(0., 0., 1., 0.16))
            .child(icon_el(icon, 14., hsla(0., 0., 1., 0.92)))
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(hsla(0., 0., 1., 0.94))
                    .child(text),
            );
        if can_retry {
            let hover = self.hover_value("pv:apple-img-retry");
            pill = pill.child(
                text_button(&p, "pv:apple-img-retry", TextButtonKind::Secondary, hover)
                    .h(px(24.))
                    .px(px(8.))
                    .rounded(px(crate::palette::concentric_radius(10.0, 5.0)))
                    .cursor_pointer()
                    .child(crate::i18n::t("重试"))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("pv:apple-img-retry", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.retry_apple_preview(cx);
                    })),
            );
        }
        Some(
            div()
                .absolute()
                .left(px(0.))
                .right(px(0.))
                .bottom(px(16.))
                .flex()
                .justify_center()
                .child(pill),
        )
    }
}
