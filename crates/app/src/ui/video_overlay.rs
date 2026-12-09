//! 软件内视频预览叠层：统一顶/底控制条 + 原生播放区（Windows WebView2 / macOS AVPlayer）。
//!
//! 画面区由本文件回填 `video_viewport`，`sync_video_webview` 每帧据此摆放子 WebView。
//! 默认静音、点击画面播放/暂停、进度条分段跳转、`Esc` 关闭、`F` 静音、`←/→` 翻页。

use crate::palette::inner_border_radius;
use crate::ui::widgets::icon_el;
use crate::AppView;
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;
use std::time::Instant;

/// 顶栏高度。
const VIDEO_TOP_H: f32 = 56.0;
/// 底栏高度。
const VIDEO_BOTTOM_H: f32 = 64.0;

fn clock(seconds: f64) -> String {
    if !seconds.is_finite() || seconds <= 0.0 {
        return "0:00".to_string();
    }
    let total = seconds.round() as u64;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

impl AppView {
    /// 视频预览是否处于兜底状态（解码失败 / 无 WebView2）。
    fn video_has_error(&self) -> bool {
        self.overlay
            .as_ref()
            .and_then(|ov| ov.video.as_ref())
            .map(|v| v.error.is_some())
            .unwrap_or(false)
    }

    /// 图库视频舞台：QuickLook / Detail 共用。坐标是窗口逻辑坐标，
    /// 这里负责回填 `video_viewport`，原生子 WebView 由 `sync_video_webview` 跟随。
    pub(crate) fn render_gallery_video_stage(
        &mut self,
        left: f32,
        top: f32,
        viewport_x: f32,
        viewport_y: f32,
        block_w: f32,
        block_h: f32,
        scale_factor: f32,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (index, standalone, error, has_path, playing, muted, position, duration) = {
            let ov = self.overlay.as_ref()?;
            let video = ov.video.as_ref()?;
            (
                ov.index,
                video.standalone,
                video.error.clone(),
                video.path.is_some(),
                video.playing,
                video.muted,
                video.position,
                video.duration.max(video.duration_ms as f64 / 1000.0),
            )
        };
        let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
            scale_factor
        } else {
            1.0
        };
        // 舞台有 1px 边框，原生子 WebView 只铺内部内容区；底部再让出 34px 播控条，
        // 否则 WebView2 子窗口会盖住 GPUI 画的播放/静音/进度按钮。
        let controls_h = if error.is_some() { 0.0 } else { 34.0 };
        self.video_viewport.set((
            viewport_x + 1.0,
            viewport_y + 1.0,
            (block_w - 2.0).max(1.0),
            (block_h - 2.0 - controls_h).max(1.0),
            scale,
        ));
        let poster = if standalone {
            None
        } else {
            let id = self.items.get(index).map(|item| item.id.clone());
            id.and_then(|id| self.thumb_for(&id, 1024))
        };
        let fallback = error.is_some();
        let fallback_text = error.unwrap_or_default();
        let mut stage = div()
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(block_w))
            .h(px(block_h))
            .rounded(px(10.))
            .border_1()
            .border_color(hsla(0., 0., 1., 0.12))
            .bg(hsla(240. / 360., 0.10, 0.04, 1.))
            .overflow_hidden()
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.45),
                offset: point(px(0.), px(12.)),
                blur_radius: px(36.),
                spread_radius: px(0.),
                inset: false,
            }]);
        #[cfg(target_os = "macos")]
        if let Some(frame) = self.mac_video.as_mut().and_then(|player| player.current_frame()) {
            stage = stage.child(
                surface(frame)
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            );
        }
        #[cfg(not(target_os = "macos"))]
        if let Some(path) = poster {
            stage = stage.child(
                img(path.as_path())
                    .size_full()
                    .rounded(px(inner_border_radius(10.0, 1.0)))
                    .object_fit(ObjectFit::Contain)
                    .opacity(0.55)
                    .image_cache(&self.image_cache),
            );
        }
        if !fallback && !has_path {
            stage = stage.child(
                v_flex()
                    .absolute()
                    .inset_0()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .rounded(px(inner_border_radius(10.0, 1.0)))
                    .bg(hsla(0., 0., 0.02, 0.55))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(hsla(0., 0., 1., 0.78))
                            .child("正在准备视频…"),
                    ),
            );
        }
        if fallback {
            stage = stage.child(
                v_flex()
                    .absolute()
                    .inset_0()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap(px(10.))
                    .rounded(px(inner_border_radius(10.0, 1.0)))
                    .bg(hsla(0., 0., 0.02, 0.72))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(0., 0., 1., 0.92))
                            .child("当前编码暂不支持软件内直接播放"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(hsla(0., 0., 1., 0.55))
                            .child(fallback_text.clone()),
                    )
                    .child(
                        div()
                            .id("video:system")
                            .mt(px(2.))
                            .h(px(30.))
                            .px(px(12.))
                            .rounded(px(8.))
                            .bg(hsla(0., 0., 1., 0.12))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(hsla(0., 0., 1., 0.92))
                            .child("用系统播放器打开")
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation()
                            })
                            .on_click(cx.listener(|this, _: &ClickEvent, _, _| {
                                if let Some(video) =
                                    this.overlay.as_ref().and_then(|ov| ov.video.as_ref())
                                {
                                    if let Some(path) = video.path.clone() {
                                        this.bg.send(crate::bg::Job::OpenPath(path));
                                    }
                                }
                            })),
                    ),
            );
        }
        // 图库视频的最小播控浮条：鼠标用户至少有播放/暂停、静音、时间与系统播放器入口。
        if !fallback {
            let play = div()
                .id("video:gallery-play")
                .w(px(26.))
                .h(px(26.))
                .rounded(px(13.))
                .bg(hsla(0., 0., 1., 0.14))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(icon_el(
                    if playing { IconName::Pause } else { IconName::Play },
                    12.,
                    hsla(0., 0., 1., 0.94),
                ))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.toggle_video_playback(cx);
                }));
            let mute = div()
                .id("video:gallery-mute")
                .w(px(24.))
                .h(px(24.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(icon_el(
                    if muted { IconName::VolumeX } else { IconName::Volume2 },
                    12.,
                    hsla(0., 0., 1., 0.78),
                ))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.toggle_video_muted(cx);
                }));
            let system = div()
                .id("video:gallery-system")
                .w(px(24.))
                .h(px(24.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(icon_el(IconName::ExternalLink, 12., hsla(0., 0., 1., 0.78)))
                .on_click(cx.listener(|this, _: &ClickEvent, _, _| {
                    if let Some(video) = this.overlay.as_ref().and_then(|ov| ov.video.as_ref()) {
                        if let Some(path) = video.path.clone() {
                            this.bg.send(crate::bg::Job::OpenPath(path));
                        }
                    }
                }));
            let mut track = h_flex().flex_1().min_w(px(24.)).items_center().gap(px(2.));
            for i in 0..10u32 {
                let filled = duration > 0.0 && position / duration >= (i as f64 + 1.0) / 10.0;
                let target = duration * (i as f64 + 0.05) / 10.0;
                track = track.child(
                    div()
                        .id(format!("video:gallery-seg:{i}"))
                        .flex_1()
                        .h(px(3.))
                        .rounded(px(2.))
                        .bg(if filled {
                            hsla(0., 0., 1., 0.92)
                        } else {
                            hsla(0., 0., 1., 0.24)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.seek_video(target, cx);
                        })),
                );
            }
            let controls = h_flex()
                .id("video:gallery-controls")
                .absolute()
                .left(px(0.))
                .right(px(0.))
                .bottom(px(0.))
                .h(px(34.))
                .px(px(8.))
                .gap(px(7.))
                .items_center()
                .bg(hsla(0., 0., 0., 0.58))
                .rounded_b(px(inner_border_radius(10.0, 1.0)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(play)
                .child(
                    div()
                        .w(px(62.))
                        .text_size(px(10.5))
                        .text_color(hsla(0., 0., 1., 0.72))
                        .child(format!("{} / {}", clock(position), clock(duration))),
                )
                .child(track)
                .child(mute)
                .child(system);
            stage = stage.child(controls);
        }
        Some(
            stage
                .id("video:stage")
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    if !this.video_has_error() {
                        this.toggle_video_playback(cx);
                    }
                }))
                .into_any_element(),
        )
    }

    pub(crate) fn render_video_overlay(
        &mut self,
        scale_factor: f32,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let now = Instant::now();
        let (prog, standalone, index) = {
            let ov = self.overlay.as_ref()?;
            let video = ov.video.as_ref()?;
            (
                ov.anim.value(now).clamp(0.0, 1.0),
                video.standalone,
                ov.index,
            )
        };
        let frame = crate::motion::overlay_frame(prog);
        let video = self.overlay.as_ref()?.video.as_ref()?;
        let title = video.title.clone();
        let duration_ms = video.duration_ms;
        let playing = video.playing;
        let muted = video.muted;
        let position = video.position;
        let duration = video.duration.max(duration_ms as f64 / 1000.0);
        let error = video.error.clone();
        let has_path = video.path.is_some();

        // 画面区域：按 16:9 或条目宽高比，双边适配。
        let aspect = self
            .items
            .get(index)
            .filter(|_| !standalone)
            .map(|item| {
                let w = item.width.max(1) as f32;
                let h = item.height.max(1) as f32;
                w / h
            })
            .filter(|a| a.is_finite() && *a > 0.1)
            .unwrap_or(16.0 / 9.0);
        let max_w = (self.viewport_w - 96.0).max(240.0);
        let max_h = (self.viewport_h - VIDEO_TOP_H - VIDEO_BOTTOM_H - 36.0).max(160.0);
        let mut block_w = max_w;
        let mut block_h = block_w / aspect;
        if block_h > max_h {
            block_h = max_h;
            block_w = block_h * aspect;
        }
        let stage_x = (self.viewport_w - block_w) * 0.5;
        let stage_y = VIDEO_TOP_H + (self.viewport_h - VIDEO_TOP_H - VIDEO_BOTTOM_H - block_h) * 0.5;
        // 逻辑像素 → WebView 物理像素必须用窗口真实缩放（首帧 sink 里还是 0）。
        let scale = if scale_factor.is_finite() && scale_factor > 0.0 {
            scale_factor
        } else {
            1.0
        };
        self.video_viewport
            .set((stage_x, stage_y, block_w, block_h, scale));

        let poster = if standalone {
            None
        } else {
            let id = self.items.get(index).map(|item| item.id.clone());
            id.and_then(|id| self.thumb_for(&id, 1024))
        };
        // 只有真错误才显示降级卡（含「用系统播放器打开」）；路径未就绪时只是轻提示，
        // 否则正常加载阶段会误闪「不支持编码」。
        let fallback = error.is_some();
        let fallback_text = error.clone().unwrap_or_default();
        let mut stage = div()
            .absolute()
            .left(px(stage_x))
            .top(px(stage_y))
            .w(px(block_w))
            .h(px(block_h))
            .rounded(px(10.))
            .border_1()
            .border_color(hsla(0., 0., 1., 0.12))
            .bg(hsla(240. / 360., 0.10, 0.04, 1.))
            .overflow_hidden()
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.45),
                offset: point(px(0.), px(12.)),
                blur_radius: px(36.),
                spread_radius: px(0.),
                inset: false,
            }]);
        #[cfg(target_os = "macos")]
        if let Some(frame) = self.mac_video.as_mut().and_then(|player| player.current_frame()) {
            stage = stage.child(
                surface(frame)
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            );
        }
        #[cfg(not(target_os = "macos"))]
        if let Some(path) = poster {
            stage = stage.child(
                img(path.as_path())
                    .size_full()
                    .rounded(px(inner_border_radius(10.0, 1.0)))
                    .object_fit(ObjectFit::Contain)
                    .opacity(0.55)
                    .image_cache(&self.image_cache),
            );
        }
        if !fallback && !has_path {
            // 封面/帧是满高块级子元素，叠层必须绝对定位，否则会被推到视野之外裁掉。
            stage = stage.child(
                v_flex()
                    .absolute()
                    .inset_0()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .rounded(px(inner_border_radius(10.0, 1.0)))
                    .bg(hsla(0., 0., 0.02, 0.55))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(hsla(0., 0., 1., 0.78))
                            .child("正在准备视频…"),
                    ),
            );
        }
        if fallback {
            stage = stage.child(
                v_flex()
                    .absolute()
                    .inset_0()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .gap(px(10.))
                    .rounded(px(inner_border_radius(10.0, 1.0)))
                    .bg(hsla(0., 0., 0.02, 0.72))
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(0., 0., 1., 0.92))
                            .child("当前编码暂不支持软件内直接播放"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(hsla(0., 0., 1., 0.55))
                            .child(fallback_text.clone()),
                    )
                    .child(
                        div()
                            .id("video:system")
                            .mt(px(2.))
                            .h(px(30.))
                            .px(px(12.))
                            .rounded(px(8.))
                            .bg(hsla(0., 0., 1., 0.12))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(12.))
                            .text_color(hsla(0., 0., 1., 0.92))
                            .child("用系统播放器打开")
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation()
                            })
                            .on_click(cx.listener(|this, _: &ClickEvent, _, _| {
                                if let Some(video) =
                                    this.overlay.as_ref().and_then(|ov| ov.video.as_ref())
                                {
                                    if let Some(path) = video.path.clone() {
                                        this.bg.send(crate::bg::Job::OpenPath(path));
                                    }
                                }
                            })),
                    ),
            );
        }
        let stage = stage
            .id("video:stage")
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if !this.video_has_error() {
                    this.toggle_video_playback(cx);
                }
            }));

        let close_btn = self
            .overlay_icon_button("ov:close", IconName::X, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.close_preview();
                cx.notify();
            }));
        let mute_btn = self
            .overlay_icon_button(
                "video:mute",
                if muted {
                    IconName::VolumeX
                } else {
                    IconName::Volume2
                },
                cx,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_video_muted(cx);
            }));
        let system_btn = self
            .overlay_icon_button("video:system-top", IconName::ExternalLink, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, _, _| {
                if let Some(video) = this.overlay.as_ref().and_then(|ov| ov.video.as_ref()) {
                    if let Some(path) = video.path.clone() {
                        this.bg.send(crate::bg::Job::OpenPath(path));
                    }
                }
            }));

        let play_btn = div()
            .id("video:play")
            .w(px(34.))
            .h(px(34.))
            .rounded(px(17.))
            .bg(hsla(0., 0., 1., 0.12))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon_el(
                if playing {
                    IconName::Pause
                } else {
                    IconName::Play
                },
                16.,
                hsla(0., 0., 1., 0.92),
            ))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_video_playback(cx);
            }));

        // 进度条：10 个透明分段，点击即跳到对应十分位（无需精确命中 2px 轨道）。
        let mut track = h_flex().flex_1().h(px(22.)).items_center().gap(px(2.));
        for i in 0..10u32 {
            let ratio = position / duration.max(0.001);
            let filled = ratio >= (i as f64 + 1.0) / 10.0;
            let target = duration * (i as f64 + 0.05) / 10.0;
            track = track.child(
                div()
                    .id(format!("video:seg:{i}"))
                    .flex_1()
                    .h(px(4.))
                    .rounded(px(2.))
                    .bg(if filled {
                        hsla(0., 0., 1., 0.92)
                    } else {
                        hsla(0., 0., 1., 0.20)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.seek_video(target, cx);
                    })),
            );
        }

        let controls = h_flex()
            .absolute()
            .left(px(0.))
            .right(px(0.))
            .bottom(px(0.))
            .h(px(VIDEO_BOTTOM_H))
            .px(px(28.))
            .items_center()
            .gap(px(14.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(play_btn)
            .child(
                div()
                    .w(px(96.))
                    .text_size(px(11.5))
                    .text_color(hsla(0., 0., 1., 0.72))
                    .child(format!("{} / {}", clock(position), clock(duration))),
            )
            .child(track)
            .child(mute_btn)
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(hsla(0., 0., 1., 0.45))
                    .child("空格 播放/暂停 · ←/→ 翻页 · F 静音 · Esc 关闭"),
            );

        let top = h_flex()
            .h(px(VIDEO_TOP_H))
            .px(px(20.))
            .items_center()
            .justify_between()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .gap(px(10.))
                    .items_center()
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(0., 0., 0.94, 1.))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(hsla(0., 0., 0.60, 1.))
                            .child(format!("视频 · {}", clock(duration))),
                    ),
            )
            .child(
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .child(system_btn)
                    .child(close_btn),
            );

        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .child(
                    div()
                        .id("video:scrim")
                        .absolute()
                        .inset_0()
                        .bg(hsla(0., 0., 0.04, 0.94 * frame.alpha))
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            // 兜底卡也允许点背景关闭，别把用户困在错误态里。
                            this.close_preview();
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .opacity(frame.alpha)
                        .pt(px(frame.translate_y))
                        .child(
                            div()
                                .absolute()
                                .left(px(0.))
                                .right(px(0.))
                                .top(px(0.))
                                .child(top),
                        )
                        .child(stage)
                        .child(
                            div()
                                .absolute()
                                .left(px(0.))
                                .right(px(0.))
                                .bottom(px(0.))
                                .child(controls),
                        ),
                ),
        )
    }
}

