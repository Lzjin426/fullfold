//! 场景 5 · 居中高清无黑边视频放大灯箱。
//!
//! 复用 `modal_shell` 搭建纯静暗色遮罩，容器严格按视频原始宽高比贴合（零黑边），
//! 承载原生 WebView 矩形探针；支持 Esc / 点空白 / 双击无缝退回正文原位续播。

use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use crate::AppView;
use crate::palette::RADIUS_CONTROL;
use crate::platform::webview::VideoViewportProbe;
use crate::ui::shared::modal_shell;
use crate::ui::video::geometry::{aspect_label, lightbox_video_box};
use crate::ui::widgets::icon_el;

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

    /// 渲染居中高清无黑边视频灯箱（未开启时返回 `None`）。
    pub fn render_video_lightbox(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let (item_id, video_id) = self.video.lightbox.clone()?;
        let (vid_w, vid_h, poster_path, title) = self.resolve_video_visual_meta(&item_id, &video_id);
        let (box_w, box_h) = lightbox_video_box(vid_w, vid_h, self.viewport_w, self.viewport_h);
        let ratio_tag = aspect_label(vid_w, vid_h);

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

        let mut stage = div()
            .id("vlb:stage")
            .relative()
            .w(px(box_w))
            .h(px(box_h))
            .bg(rgb(0x101012))
            .border_1()
            .border_color(hsla(0., 0., 1., 0.14))
            .overflow_hidden()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        if let Some(poster) = poster_path {
            // 高清视频封面同样走主图片缓存，避免大原图滞留在无界全局资产缓存里。
            stage = stage.child(
                img(poster)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .image_cache(&self.library.image_cache),
            );
        }
        stage = stage.child(probe);

        let top_bar = h_flex()
            .w(px(box_w))
            .items_center()
            .justify_between()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .child(
                        div()
                            .px(px(8.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .bg(hsla(0., 0., 1., 0.10))
                            .text_size(px(11.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(0., 0., 1., 0.90))
                            .child(ratio_tag),
                    )
                    .child(
                        div()
                            .max_w(px((box_w - 160.0).max(160.0)))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(12.5))
                            .text_color(hsla(0., 0., 1., 0.82))
                            .child(title),
                    ),
            )
            .child(
                h_flex()
                    .id("vlb:close")
                    .h(px(28.))
                    .px(px(10.))
                    .gap(px(5.))
                    .rounded_full()
                    .bg(hsla(0., 0., 1., 0.12))
                    .border_1()
                    .border_color(hsla(0., 0., 1., 0.16))
                    .hover(|s| s.bg(hsla(0., 0., 1., 0.20)))
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(11.5))
                    .text_color(hsla(0., 0., 1., 0.94))
                    .child(icon_el(IconName::X, 12., hsla(0., 0., 1., 0.94)))
                    .child("Esc")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_video_lightbox(None, cx);
                    })),
            );

        let mut content_col = v_flex()
            .gap(px(10.))
            .items_center()
            .child(top_bar)
            .child(stage);
        let note_target = crate::state::media_notes::MediaNoteTarget::video(
            item_id.clone(),
            video_id.clone(),
        );
        if crate::snapshot_webview::video_webview_supported()
            && self.media_notes_current_target().as_ref() == Some(&note_target)
        {
            let model = self.media_notes_video_bar_model(
                &note_target,
                box_w.clamp(220.0, 485.0),
                0,
            );
            let bar = crate::ui::media_notes::render_video_notes_bar(
                self.palette,
                &model,
                self.media_notes.bar_bounds.clone(),
                self.media_notes.rail_bounds.clone(),
                cx.weak_entity(),
            );
            content_col = content_col.child(bar);
        }

        Some(
            modal_shell::frame()
                .id("vlb:backdrop")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.close_video_lightbox(None, cx);
                    }),
                )
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(modal_shell::backdrop(hsla(0., 0., 0.04, 0.86)))
                .child(modal_shell::centered().child(content_col)),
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
