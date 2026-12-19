//! 视频放大播放灯箱（对应主稿场景 35「放大播放」）。
//!
//! 整屏等比大画面 + 与正文原位视频共用的宿主控制条 + 右上 34×34 玻璃圆形 X；
//! 不再渲染比例/标题顶栏与 Esc 胶囊。支持 Esc / 点空白 / 双击无缝退回正文原位续播。

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::component::v_flex;
use gpui_kit::*;

use crate::AppView;
use crate::palette::{RADIUS_CONTROL, RADIUS_NOTIFICATION, RADIUS_PILL, inner_border_radius};
use crate::platform::webview::{SnapshotState, VideoViewportProbe};
use crate::ui::shared::modal_shell;
use crate::ui::widgets::icon_el;
use crate::ui::video::geometry::lightbox_video_box;
use crate::ui::video::inline_chrome::{
    VideoBarSkin, VideoHostBarModel, render_video_host_bar,
};

impl AppView {
    /// 打开居中高清视频放大灯箱（从当前秒数无缝衔接，不重头播）。
    pub(crate) fn open_video_lightbox(
        &mut self,
        item_id: String,
        video_id: String,
        sec: Option<f64>,
        cx: &mut Context<Self>,
    ) {
        if let Some(s) = sec.filter(|s| s.is_finite() && *s >= 0.0) {
            self.video.record_progress(&video_id, s);
            self.video.resume_sec.insert((item_id.clone(), video_id.clone()), s);
        }
        self.dismiss_transient_overlays();
        self.video.lightbox = Some((item_id.clone(), video_id.clone()));
        self.video.activate_video(item_id, video_id);
        self.notify_reader_text_view(cx);
        cx.notify();
    }

    /// 退出视频放大灯箱，保留播放进度平滑回到正文原位继续播。
    pub(crate) fn close_video_lightbox(&mut self, sec: Option<f64>, cx: &mut Context<Self>) {
        let Some((item_id, video_id)) = self.video.lightbox.take() else {
            return;
        };
        if let Some(s) = sec.filter(|s| s.is_finite() && *s >= 0.0) {
            self.video.resume_sec.insert((item_id.clone(), video_id.clone()), s);
        }
        // 重新固化一次原位续播秒数，让正文 WebView 从当前秒无缝衔接。
        let resume = self
            .video
            .resume_sec
            .get(&(item_id.clone(), video_id.clone()))
            .copied()
            .filter(|s| *s > 0.05);
        self.video.active_video = Some((item_id.clone(), video_id.clone()));
        self.video.last_active_video = Some((item_id, video_id));
        self.video.active_video_resume_sec = resume;
        self.video.active_video_activated_gen = self.video.paint_gen;
        self.video.active_video_autoscroll_pending = true;
        self.video.video_rect_probe.set(VideoViewportProbe::default());
        self.notify_reader_text_view(cx);
        cx.notify();
    }

    /// 渲染放大播放灯箱（未开启时返回 `None`）。
    pub fn render_video_lightbox(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let (item_id, video_id) = self.video.lightbox.clone()?;
        let p = self.palette;
        let (vid_w, vid_h, poster_path, _title) =
            self.resolve_video_visual_meta(&item_id, &video_id);
        let (box_w, box_h) =
            lightbox_video_box(vid_w, vid_h, self.viewport_w, (self.viewport_h - 40.0).max(200.0));
        let supported = crate::snapshot_webview::video_webview_supported();

        // 播放态 canvas 探针每帧上报活跃视频矩形，宿主原位贴合原生 WebView。
        let probe_sink = self.video.video_rect_probe.clone();
        let paint_gen = self.video.paint_gen;
        let scale = window.scale_factor();
        let probe = canvas(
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
        .size_full();

        let media_radius = inner_border_radius(RADIUS_NOTIFICATION, 1.0);
        let mut stage = div()
            .id("vlb:stage")
            .relative()
            .w(px(box_w))
            .h(px(box_h))
            .bg(rgb(0x14161b))
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        if let Some(poster) = poster_path {
            stage = stage.child(
                img(poster)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .rounded(px(media_radius))
                    .object_fit(ObjectFit::Contain)
                    .image_cache(&self.library.image_cache),
            );
        }
        stage = stage.child(probe);
        match self.snapshot_webview.state() {
            SnapshotState::Ready => {}
            SnapshotState::Creating | SnapshotState::Idle => {
                stage = stage.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .px(px(12.))
                                .py(px(6.))
                                .rounded(px(RADIUS_CONTROL))
                                .bg(hsla(0., 0., 0., 0.56))
                                .text_size(px(12.5))
                                .text_color(hsla(0., 0., 1., 0.94))
                                .child(crate::i18n::t("正在准备播放器…")),
                        ),
                );
            }
            SnapshotState::Failed(msg) => {
                let msg_text = crate::i18n::tf(
                    "无法内嵌播放：{msg}",
                    &[("msg", format!("{}", msg))],
                );
                let weak_close = cx.weak_entity();
                stage = stage.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            v_flex()
                                .max_w(px(360.))
                                .px(px(16.))
                                .py(px(12.))
                                .gap(px(10.))
                                .items_center()
                                .bg(hsla(0., 0., 0., 0.78))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .text_color(hsla(0., 0., 1., 0.95))
                                        .child(msg_text),
                                )
                                .child(
                                    div()
                                        .id("vlb:err-close")
                                        .px(px(12.))
                                        .h(px(28.))
                                        .rounded(px(RADIUS_CONTROL))
                                        .bg(hsla(0., 0., 1., 0.14))
                                        .hover(|s| s.bg(hsla(0., 0., 1., 0.24)))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .text_size(px(12.))
                                        .text_color(hsla(0., 0., 1., 0.90))
                                        .child(crate::i18n::t("关闭"))
                                        .on_click(move |_, _, cx| {
                                            let _ = weak_close.update(cx, |app, cx| {
                                                app.close_video_lightbox(None, cx);
                                            });
                                        }),
                                ),
                        ),
                );
            }
        }

        let (fallback_duration, ready_file) = self
            .clip_reader
            .as_ref()
            .filter(|c| c.item.as_ref().is_some_and(|i| i.id == item_id))
            .and_then(|c| c.item.as_ref().map(|i| (i, c.dir.as_deref())))
            .and_then(|(item, dir)| {
                item.effective_videos()
                    .into_iter()
                    .find(|v| v.id == video_id)
                    .map(|v| {
                        let ready = crate::ui::reader_video::resolve_playable_video_file(
                            dir,
                            item,
                            &v,
                            None,
                        )
                        .is_some();
                        (v.duration_ms, ready)
                    })
            })
            .unwrap_or((0, false));
        let target = crate::state::media_notes::MediaNoteTarget::video(
            item_id.clone(),
            video_id.clone(),
        );
        let notes = self.media_notes_video_bar_model(&target, box_w, fallback_duration);
        let current_sec = notes.display_ms() as f64 / 1000.0;
        let controls = render_video_host_bar(
            p,
            VideoHostBarModel {
                notes,
                item_id: item_id.clone(),
                video_id: video_id.clone(),
                id_prefix: "vlb".to_string(),
                ready: ready_file,
                active: true,
                in_lightbox: true,
                supported,
                show_maximize: true,
                muted: self.settings.video_muted,
                volume: self.settings.video_volume,
                skin: VideoBarSkin::Attached,
                bar_bounds: self.media_notes.bar_bounds.clone(),
                rail_bounds: self.media_notes.rail_bounds.clone(),
            },
            cx.weak_entity(),
        );

        let panel = v_flex()
            .id("vlb:panel")
            .w(px(box_w))
            .rounded(px(RADIUS_NOTIFICATION))
            .overflow_hidden()
            .bg(rgb(0x181920))
            .shadow(crate::ui::widgets::popup_shadow(p.is_dark))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(stage)
            .child(controls);

        // 右上 34×34 玻璃圆形 X（挂在整屏遮罩上，对应样例 `.vclose top:12 right:12`）。
        let close_btn = div()
            .id("vlb:close-circle")
            .absolute()
            .top(px(12.))
            .right(px(12.))
            .w(px(34.))
            .h(px(34.))
            .rounded(px(RADIUS_PILL))
            .bg(crate::palette::with_alpha(0x1D2026, 0.565))
            .border_1()
            .border_color(hsla(0., 0., 1., 0.14))
            .hover(|s| s.bg(crate::palette::with_alpha(0x111111, 0.78)))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .occlude()
            .when_some(super::dev_probe("vlb:close-circle"), |d, probe| {
                d.child(probe)
            })
            .child(icon_el(IconName::X, 16., white()))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.close_video_lightbox(Some(current_sec), cx);
            }));

        let backdrop_color = if p.is_dark {
            crate::palette::alpha_mul(rgb(0x131821).into(), 0.62)
        } else {
            crate::palette::alpha_mul(rgb(0x131821).into(), 0.22)
        };
        Some(
            modal_shell::frame()
                .id("vlb:backdrop")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.close_video_lightbox(Some(current_sec), cx);
                    }),
                )
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(modal_shell::backdrop(backdrop_color))
                .child(modal_shell::centered().child(panel))
                .child(close_btn),
        )
    }

    /// 读取指定 `(item_id, video_id)` 的真实尺寸（优先元数据 + 动态探测缓存 + 封面文件头）、封面路径与标题。
    pub(crate) fn resolve_video_visual_meta(
        &self,
        item_id: &str,
        video_id: &str,
    ) -> (u32, u32, Option<std::path::PathBuf>, String) {
        let mut w = 0u32;
        let mut h = 0u32;
        let mut poster = None;
        let mut title = String::new();
        if let Some((pw, ph)) = self
            .video
            .probed_dims
            .get(&(item_id.to_string(), video_id.to_string()))
            .copied()
        {
            w = pw;
            h = ph;
        }
        if let Some(clip) = self
            .clip_reader
            .as_ref()
            .filter(|c| c.item.as_ref().is_some_and(|i| i.id == item_id))
            && let Some(item) = clip.item.as_ref()
        {
            title = item.title.clone();
            if let Some(v) = item.effective_videos().into_iter().find(|v| v.id == video_id) {
                if w == 0 || h == 0 {
                    w = v.width;
                    h = v.height;
                }
                poster = crate::ui::reader_video::resolve_video_poster_path(
                    clip.dir.as_deref(),
                    Some(&v),
                    None,
                );
            }
        }
        if (w == 0 || h == 0)
            && let Some(p) = poster.as_deref()
            && let Some((pw, ph)) = crate::ui::video::geometry::probe_poster_dimensions(p)
        {
            w = pw;
            h = ph;
        }
        if title.is_empty()
            && let Some(s) = self.collection.items.iter().find(|i| i.id == item_id)
        {
            title = s.title.clone();
            if w == 0 || h == 0 {
                w = s.width;
                h = s.height;
            }
        }
        (w, h, poster, title)
    }
}
