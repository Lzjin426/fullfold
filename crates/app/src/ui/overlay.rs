//! 全窗浮层：
//! - 高清空格预览（优先加载无损原图，ObjectFit::Contain 不裁切长图/宽图，双边视口适配，
//!   顶栏快捷收藏/复制/Finder/删除/缩放还原，点背景关闭，双击缩放，翻页同步选区）
//! - 统一右键上下文菜单（卡片/多选、文件夹、回收站）
//! - 统一弹窗（新建根/子文件夹、重命名、删除确认、清空回收站、彻底删除）
//! - 欢迎页与外部拖拽导入蒙层

use crate::api::{Folder, ItemKind};
use crate::bg::Job;
use crate::motion::overlay_frame;
use crate::palette::{alpha_mul, folder_color, hex_to_hsla, mix};
use crate::ui::onboarding::is_first_run_onboarding;
use crate::ui::widgets::*;
#[cfg(target_os = "macos")]
use std::rc::Rc;
use crate::{AppView, ContextMenuKind, DialogKind, NavSel};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::path::PathBuf;
use std::time::Instant;

impl AppView {
    // ---------- 高清空格大图预览 ----------

    pub fn render_overlay(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        self.sync_preview_video();
        let now = Instant::now();
        let (prog, index, zoom, pan) = {
            let ov = self.overlay.as_ref()?;
            (
                ov.anim.value(now).clamp(0.0, 1.0),
                ov.index,
                ov.zoom,
                ov.pan,
            )
        };
        let frame = overlay_frame(prog);
        let p = self.palette;
        let item = self.items.get(index)?.clone();
        let total = self.items.len();

        let c0 = item
            .palette
            .first()
            .map(|c| hex_to_hsla(c))
            .unwrap_or(p.subtle);
        let c1 = item.palette.get(2).map(|c| hex_to_hsla(c)).unwrap_or(c0);

        // 双边视口约束适配（绝不截断长图/超宽图，也不溢出上下顶底栏）
        let max_w = (self.viewport_w - 132.0).max(240.0);
        let max_h = (self.viewport_h - 136.0).max(200.0);
        let img_w = item.width.max(1) as f32;
        let img_h = item.height.max(1) as f32;
        let fit_scale = (max_w / img_w).min(max_h / img_h);
        let block_w = (img_w * fit_scale * zoom).clamp(80.0, 6000.0);
        let block_h = (img_h * fit_scale * zoom).clamp(80.0, 6000.0);

        let is_video = item.kind == ItemKind::Video;
        // 视频：原文件不能当图片显示，首帧送达前显示库内封面（回退缩略图）。
        // 动图（GIF/WebP/APNG）只用静态首帧缩略图，避免 GPUI 全帧解码吃掉数百 MB。
        // 静态图优先加载库内无损原图，未就绪时回退 1024px 缩略图。
        let display_path = if is_video {
            self.preview_video()
                .and_then(|v| v.poster.clone())
                .or_else(|| self.thumb_for(&item.id, 1024))
        } else if crate::is_animated_ext(&item.ext) {
            self.thumb_for(&item.id, 1024)
        } else {
            self.original_for_preview(&item.id)
                .or_else(|| self.thumb_for(&item.id, 1024))
        };
        let poster_el = display_path.map(|path| {
            img(path.as_path())
                .size_full()
                .rounded(px(8.))
                .object_fit(ObjectFit::Contain)
                .image_cache(&self.image_cache)
                .into_any_element()
        });
        #[cfg(target_os = "macos")]
        let video_frame = self
            .preview_video_mut()
            .and_then(|v| v.player.as_mut())
            .and_then(|player| player.current_frame());
        #[cfg(target_os = "macos")]
        let media_el = match video_frame {
            Some(frame) => Some(
                surface(frame)
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .into_any_element(),
            ),
            None => poster_el,
        };
        #[cfg(not(target_os = "macos"))]
        let media_el = poster_el;
        let video_bar = if is_video {
            Some(self.render_video_controls(&item.id, item.duration_ms, cx))
        } else {
            None
        };
        let shortcut_hint = if is_video && cfg!(target_os = "macos") {
            "← → 翻页 · 空格 播放/暂停 · F 收藏 · Cmd+C 复制 · Del 删除 · Esc 关闭"
        } else {
            "← → 翻页 · F 收藏 · Cmd+C 复制 · Del 删除 · 双击/0 缩放 · 空格/点背景关闭"
        };

        let counter = format!("{} / {}", index + 1, total);
        let zoom_pct = format!("{}%", (zoom * 100.0).round() as u32);
        let filename = item.title.clone();
        let dims = if is_video && item.duration_ms > 0 {
            format!(
                "{} × {} · {}",
                item.width,
                item.height,
                format_duration(item.duration_ms)
            )
        } else {
            format!("{} × {}", item.width, item.height)
        };
        let fav = item.favorite;
        let item_id_fav = item.id.clone();
        let item_id_copy = item.id.clone();
        let item_id_finder = item.id.clone();
        let item_id_del = item.id.clone();

        let prev_key = "ov:prev";
        let prev_hover = self.hover_value(prev_key);
        let next_key = "ov:next";
        let next_hover = self.hover_value(next_key);

        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                    let dy = match ev.delta {
                        ScrollDelta::Lines(d) => d.y,
                        ScrollDelta::Pixels(d) => d.y.as_f32() / 40.0,
                    };
                    if let Some(ov) = &mut this.overlay {
                        ov.zoom = (ov.zoom * (1.0 + dy * 0.08)).clamp(0.25, 8.0);
                    }
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        if let Some(ov) = &mut this.overlay {
                            ov.drag = Some(ev.position);
                            ov.dragged = false;
                        }
                        cx.notify();
                    }),
                )
                .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                    #[cfg(target_os = "macos")]
                    if this.preview_video_scrubbing() {
                        // 窗口外松开鼠标时收不到 mouse_up；左键已不再按下就自愈复位。
                        let is_left_pressed = ev.pressed_button == Some(MouseButton::Left);
                        if !is_left_pressed {
                            if let Some(video) = this.preview_video_mut() {
                                video.scrubbing = false;
                            }
                            cx.notify();
                            return;
                        }
                        this.scrub_preview_video(ev.position.x);
                        cx.notify();
                        return;
                    }
                    if let Some(ov) = &mut this.overlay {
                        if let Some(last) = ov.drag {
                            let dx = ev.position.x - last.x;
                            let dy = ev.position.y - last.y;
                            if dx.as_f32().abs() > 2.0 || dy.as_f32().abs() > 2.0 {
                                ov.dragged = true;
                            }
                            ov.pan = point(ov.pan.x + dx, ov.pan.y + dy);
                            ov.drag = Some(ev.position);
                            cx.notify();
                        }
                    }
                }))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseUpEvent, _, cx| {
                        if let Some(ov) = &mut this.overlay {
                            ov.drag = None;
                            if let Some(video) = &mut ov.video {
                                video.scrubbing = false;
                            }
                        }
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(hsla(0., 0., 0.04, 0.92 * frame.alpha)),
                )
                .child(
                    v_flex()
                        .relative()
                        .size_full()
                        .opacity(frame.alpha)
                        .pt(px(frame.translate_y))
                        // 顶栏（文件名/尺寸 + 快捷操作：缩放还原/收藏/复制/Finder/删除/关闭）
                        .child(
                            h_flex()
                                .h(px(56.))
                                // macOS 原生红绿灯在左上角（x=16，宽 52），顶栏内容让出安全区。
                                .pl(px(if cfg!(target_os = "macos") {
                                    crate::MAC_TRAFFIC_LIGHT_SAFE_W
                                } else {
                                    20.
                                }))
                                .pr(px(20.))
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
                                                .child(filename),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .text_color(hsla(0., 0., 0.60, 1.))
                                                .child(dims),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .gap(px(6.))
                                        .items_center()
                                        .child(
                                            div()
                                                .id("ov:zoom")
                                                .h(px(28.))
                                                .px(px(10.))
                                                .rounded(px(14.))
                                                .bg(hsla(0., 0., 1., 0.10))
                                                .flex()
                                                .items_center()
                                                .cursor_pointer()
                                                .text_size(px(11.5))
                                                .text_color(hsla(0., 0., 0.90, 1.))
                                                .child(zoom_pct)
                                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                                    if let Some(ov) = &mut this.overlay {
                                                        ov.zoom = 1.0;
                                                        ov.pan = point(px(0.), px(0.));
                                                    }
                                                    cx.notify();
                                                })),
                                        )
                                        .child(
                                            self.overlay_icon_button_tinted(
                                                "ov:fav",
                                                IconName::Star,
                                                if fav {
                                                    rgb(0xF59E0B).into()
                                                } else {
                                                    hsla(0., 0., 0.92, 1.)
                                                },
                                                cx,
                                            )
                                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                                this.toggle_favorite_for(
                                                    vec![item_id_fav.clone()],
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            self.overlay_icon_button("ov:copy", IconName::Copy, cx)
                                                .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                                                    this.bg.send(Job::CopyItems(vec![
                                                        item_id_copy.clone(),
                                                    ]));
                                                })),
                                        )
                                        .child(
                                            self.overlay_icon_button(
                                                "ov:finder",
                                                IconName::FolderOpen,
                                                cx,
                                            )
                                            .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                                                this.bg.send(Job::RevealInFinder(
                                                    item_id_finder.clone(),
                                                ));
                                            })),
                                        )
                                        .child(
                                            self.overlay_icon_button("ov:del", IconName::Trash, cx)
                                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                                    if this.nav == NavSel::Trash {
                                                        this.close_preview();
                                                        this.open_confirm_purge_dialog(
                                                            vec![item_id_del.clone()],
                                                            cx,
                                                        );
                                                    } else {
                                                        if this.items.len() <= 1 {
                                                            this.close_preview();
                                                        } else if let Some(ov) = &mut this.overlay {
                                                            if ov.index + 1 >= this.items.len() {
                                                                ov.index = ov.index.saturating_sub(1);
                                                            }
                                                            ov.zoom = 1.0;
                                                            ov.pan = point(px(0.), px(0.));
                                                        }
                                                        this.trash_items(
                                                            vec![item_id_del.clone()],
                                                            cx,
                                                        );
                                                    }
                                                })),
                                        )
                                        .child(
                                            self.overlay_icon_button("ov:close", IconName::X, cx)
                                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                                    this.close_preview();
                                                    cx.notify();
                                                })),
                                        ),
                                ),
                        )
                        // 主图区（点击背景无拖动时关闭预览；双击图片 1x <-> 2x 缩放）
                        .child(
                            div()
                                .id("ov:stage")
                                .relative()
                                .flex_1()
                                .min_h(px(0.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .overflow_hidden()
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    let dragged = this
                                        .overlay
                                        .as_ref()
                                        .map(|ov| ov.dragged)
                                        .unwrap_or(false);
                                    if !dragged {
                                        this.close_preview();
                                        cx.notify();
                                    }
                                }))
                                .child(
                                    div()
                                        .id("ov:img")
                                        .ml(pan.x)
                                        .mt(pan.y)
                                        .w(px(block_w))
                                        .h(px(block_h))
                                        .rounded(px(8.))
                                        .bg(mix(c0, c1, 0.25))
                                        .overflow_hidden()
                                        .shadow(popup_shadow(true))
                                        .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                                            cx.stop_propagation();
                                            if ev.click_count() >= 2 {
                                                if let Some(ov) = &mut this.overlay {
                                                    ov.zoom = if (ov.zoom - 1.0).abs() < 0.15 {
                                                        2.0
                                                    } else {
                                                        1.0
                                                    };
                                                    ov.pan = point(px(0.), px(0.));
                                                }
                                                cx.notify();
                                            }
                                        }))
                                        .children(media_el),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .left(px(18.))
                                        .top(px(0.))
                                        .bottom(px(0.))
                                        .flex()
                                        .items_center()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .child(
                                            self.overlay_nav_button(
                                                prev_key,
                                                prev_hover,
                                                IconName::ChevronLeft,
                                            )
                                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                                this.set_hover_target(
                                                    "ov:prev",
                                                    if *h { 1. } else { 0. },
                                                );
                                                cx.notify();
                                            }))
                                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                                cx.stop_propagation();
                                                this.preview_step(-1, cx);
                                            })),
                                        ),
                                )
                                .child(
                                    div()
                                        .absolute()
                                        .right(px(18.))
                                        .top(px(0.))
                                        .bottom(px(0.))
                                        .flex()
                                        .items_center()
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .child(
                                            self.overlay_nav_button(
                                                next_key,
                                                next_hover,
                                                IconName::ChevronRight,
                                            )
                                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                                this.set_hover_target(
                                                    "ov:next",
                                                    if *h { 1. } else { 0. },
                                                );
                                                cx.notify();
                                            }))
                                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                                cx.stop_propagation();
                                                this.preview_step(1, cx);
                                            })),
                                        ),
                                ),
                        )
                        // 视频控制条（播放/暂停、进度、时间、静音；非 macOS 为外部打开按钮）
                        .children(video_bar)
                        // 底栏
                        .child(
                            v_flex()
                                .h(px(56.))
                                .items_center()
                                .justify_center()
                                .gap(px(2.))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(hsla(0., 0., 0.85, 1.))
                                        .child(counter),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(hsla(0., 0., 0.55, 1.))
                                        .child(shortcut_hint),
                                ),
                        ),
                ),
        )
    }

    /// 视频控制条：播放/暂停、可拖动进度条、当前/总时长、静音。
    /// 播放器创建失败时退化为「用系统播放器打开」。
    #[cfg(target_os = "macos")]
    fn render_video_controls(
        &mut self,
        item_id: &str,
        fallback_ms: u64,
        cx: &mut Context<Self>,
    ) -> Div {
        let video = self.preview_video();
        let player = video.and_then(|v| v.player.as_ref());
        let player_failed = video.is_some_and(|v| v.started) && player.is_none();
        if player_failed {
            return self.render_open_external_bar(item_id, cx);
        }
        let playing = player.is_some_and(|p| p.is_playing());
        let muted = player.is_some_and(|p| p.is_muted());
        let position = player.map(|p| p.position()).unwrap_or(0.0);
        let duration = player
            .map(|p| p.duration())
            .filter(|d| *d > 0.0)
            .unwrap_or(fallback_ms as f64 / 1000.0);
        let progress = if duration > 0.0 {
            (position / duration).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let seek_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>> =
            video.map(|v| v.seek_bounds.clone()).unwrap_or_default();
        let current_text = format_duration((position * 1000.0) as u64);
        let total_text = format_duration((duration * 1000.0) as u64);
        let time_color = hsla(0., 0., 0.85, 1.);

        video_bar_row().child(
            h_flex()
                .w(px(560.))
                .max_w(px((self.viewport_w - 48.0).max(240.0)))
                .h(px(40.))
                .px(px(6.))
                .gap(px(10.))
                .items_center()
                .rounded(px(20.))
                .bg(hsla(0., 0., 1., 0.08))
                .child(
                    self.overlay_icon_button(
                        "ov:play",
                        if playing { IconName::Pause } else { IconName::Play },
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.toggle_preview_video();
                        cx.notify();
                    })),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(time_color)
                        .child(current_text),
                )
                .child(
                    div()
                        .id("ov:seek")
                        .relative()
                        .flex_1()
                        .h(px(20.))
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .child(
                            div()
                                .relative()
                                .w_full()
                                .h(px(4.))
                                .rounded(px(2.))
                                .bg(hsla(0., 0., 1., 0.18))
                                .child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .top_0()
                                        .h_full()
                                        .w(relative(progress))
                                        .rounded(px(2.))
                                        .bg(hsla(0., 0., 0.96, 1.)),
                                ),
                        )
                        .child(
                            canvas(
                                move |bounds, _, _| seek_bounds.set(Some(bounds)),
                                |_, _, _, _| {},
                            )
                            .absolute()
                            .size_full(),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                if let Some(video) = this.preview_video_mut() {
                                    video.scrubbing = true;
                                }
                                this.scrub_preview_video(ev.position.x);
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(time_color)
                        .child(total_text),
                )
                .child(
                    self.overlay_icon_button(
                        "ov:mute",
                        if muted { IconName::VolumeX } else { IconName::Volume2 },
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        let player = this
                            .preview_video_mut()
                            .and_then(|v| v.player.as_mut());
                        if let Some(player) = player {
                            let muted = player.is_muted();
                            player.set_muted(!muted);
                        }
                        cx.notify();
                    })),
                ),
        )
    }

    /// 非 macOS 不内嵌播放：只给「用系统播放器打开」。
    #[cfg(not(target_os = "macos"))]
    fn render_video_controls(
        &mut self,
        item_id: &str,
        _fallback_ms: u64,
        cx: &mut Context<Self>,
    ) -> Div {
        self.render_open_external_bar(item_id, cx)
    }

    fn render_open_external_bar(&mut self, item_id: &str, cx: &mut Context<Self>) -> Div {
        let id = item_id.to_string();
        let hover = self.hover_value("ov:open-ext");
        video_bar_row().child(
            h_flex()
                .id("ov:open-ext")
                .h(px(34.))
                .px(px(14.))
                .gap(px(8.))
                .items_center()
                .rounded(px(17.))
                .bg(hsla(0., 0., 1., 0.10 + 0.12 * hover))
                .cursor_pointer()
                .text_size(px(12.5))
                .text_color(hsla(0., 0., 0.94, 1.))
                .child(icon_el(IconName::ExternalLink, 14., hsla(0., 0., 0.94, 1.)))
                .child("用系统播放器打开")
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("ov:open-ext", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                    this.bg.send(Job::OpenExternal(id.clone()));
                })),
        )
    }

    /// 是否正在拖动视频进度条。
    #[cfg(target_os = "macos")]
    fn preview_video_scrubbing(&self) -> bool {
        self.preview_video().is_some_and(|v| v.scrubbing)
    }

    /// 按指针横坐标跳转视频进度。
    #[cfg(target_os = "macos")]
    fn scrub_preview_video(&mut self, x: Pixels) {
        let Some(video) = self.preview_video_mut() else {
            return;
        };
        let Some(bounds) = video.seek_bounds.get() else {
            return;
        };
        let Some(player) = video.player.as_mut() else {
            return;
        };
        let duration = player.duration();
        let width = bounds.size.width.as_f32();
        let can_seek = duration > 0.0 && width > 0.0;
        if !can_seek {
            return;
        }
        let fraction = ((x - bounds.origin.x).as_f32() / width).clamp(0.0, 1.0) as f64;
        player.seek(fraction * duration);
    }

    fn overlay_icon_button(
        &self,
        key: &str,
        icon: IconName,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.overlay_icon_button_tinted(key, icon, hsla(0., 0., 0.94, 1.), cx)
    }

    fn overlay_icon_button_tinted(
        &self,
        key: &str,
        icon: IconName,
        tint: Hsla,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hover = self.hover_value(key);
        div()
            .id(key.to_string())
            .w(px(30.))
            .h(px(30.))
            .rounded(px(15.))
            .bg(hsla(0., 0., 1., 0.10 + 0.12 * hover))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon_el(icon, 14.5, tint))
            .on_hover(cx.listener({
                let key = key.to_string();
                move |this, h: &bool, _, cx| {
                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                    cx.notify();
                }
            }))
    }

    fn overlay_nav_button(&self, key: &str, hover: f32, icon: IconName) -> Stateful<Div> {
        div()
            .id(key.to_string())
            .w(px(38.))
            .h(px(38.))
            .rounded(px(19.))
            .bg(hsla(0., 0., 1., 0.10 + 0.12 * hover))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icon_el(icon, 19., hsla(0., 0., 0.94, 1.)))
    }

    // ---------- 文章阅读页（叠层） ----------

    pub fn render_reader(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let now = Instant::now();
        let (prog, closing) = {
            let rd = self.reader.as_ref()?;
            (rd.anim.value(now).clamp(0.0, 1.0), rd.closing)
        };
        let frame = overlay_frame(prog);
        let p = self.palette;
        let (title, markdown, error, source_line) = {
            let rd = self.reader.as_ref()?;
            (
                rd.title.clone(),
                rd.markdown.clone(),
                rd.error.clone(),
                self.reader_source_line(),
            )
        };
        let dir = self.reader.as_ref().and_then(|rd| rd.dir.clone());
        let _ = closing;

        let panel_w = (self.viewport_w - 160.0).clamp(420.0, 880.0);
        let panel_h = (self.viewport_h - 120.0).max(360.0);

        let body: AnyElement = if let Some(text) = markdown {
            let image_dir = dir.clone();
            div()
                .flex_1()
                .min_h(px(0.))
                .overflow_y_scrollbar()
                .px(px(36.))
                .pt(px(18.))
                .pb(px(28.))
                .child(
                    TextView::markdown(
                        SharedString::from(format!("rd-md-{title}")),
                        SharedString::from(text),
                    )
                    .selectable(true)
                    .image_source(move |uri: &SharedUri| {
                        let dest = uri.to_string();
                        if dest.contains("://") {
                            return ImageSource::from(dest);
                        }
                        match &image_dir {
                            Some(dir) => ImageSource::from(dir.join(dest)),
                            None => ImageSource::from(dest),
                        }
                    }),
                )
                .into_any_element()
        } else if let Some(err) = error {
            div()
                .flex_1()
                .px(px(36.))
                .pt(px(24.))
                .text_size(px(13.))
                .text_color(p.danger)
                .child(format!("正文加载失败：{err}"))
                .into_any_element()
        } else {
            div()
                .flex_1()
                .px(px(36.))
                .pt(px(24.))
                .text_size(px(13.))
                .text_color(p.text_tertiary)
                .child("正在载入正文…")
                .into_any_element()
        };

        let btn_hover_copy = self.hover_value("rd:copy");
        let btn_hover_export = self.hover_value("rd:export");

        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        // 点背景关闭（面板自身会 stop_propagation）
                        let _ = ev;
                        this.close_reader();
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(hsla(0., 0., 0.04, 0.92 * frame.alpha)),
                )
                .child(
                    v_flex()
                        .relative()
                        .size_full()
                        .items_center()
                        .justify_center()
                        .opacity(frame.alpha)
                        .pt(px(frame.translate_y))
                        .child(
                            v_flex()
                                .relative()
                                .w(px(panel_w))
                                .h(px(panel_h))
                                .rounded(px(crate::palette::RADIUS_DIALOG))
                                .bg(p.raised)
                                .border_1()
                                .border_color(p.card_border)
                                .overflow_hidden()
                                .shadow(vec![BoxShadow {
                                    color: hsla(0., 0., 0., 0.35),
                                    offset: point(px(0.), px(18.)),
                                    blur_radius: px(48.),
                                    spread_radius: px(0.),
                                    inset: false,
                                }])
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(
                                    h_flex()
                                        .h(px(56.))
                                        .px(px(16.))
                                        .gap(px(10.))
                                        .items_center()
                                        .border_b_1()
                                        .border_color(p.divider)
                                        .child(
                                            self.overlay_icon_button_tinted(
                                                "rd:close",
                                                IconName::X,
                                                p.text_secondary,
                                                cx,
                                            )
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _, cx| {
                                                    this.close_reader();
                                                    cx.notify();
                                                },
                                            )),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w(px(0.))
                                                .gap(px(1.))
                                                .child(
                                                    div()
                                                        .text_size(px(14.))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(p.text)
                                                        .text_ellipsis()
                                                        .child(title),
                                                )
                                                .when(!source_line.is_empty(), |d| {
                                                    d.child(
                                                        div()
                                                            .text_size(px(11.5))
                                                            .text_color(p.text_tertiary)
                                                            .text_ellipsis()
                                                            .child(source_line),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .id("rd:copy")
                                                .h(px(30.))
                                                .px(px(12.))
                                                .rounded(px(15.))
                                                .bg(alpha_mul(p.hover, 0.4 + 0.6 * btn_hover_copy))
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .cursor_pointer()
                                                .on_click(cx.listener(
                                                    |this, _: &ClickEvent, _, cx| {
                                                        this.reader_copy(cx);
                                                    },
                                                ))
                                                .on_hover(cx.listener(
                                                    |this, h: &bool, _, cx| {
                                                        this.set_hover_target(
                                                            "rd:copy",
                                                            if *h { 1. } else { 0. },
                                                        );
                                                        cx.notify();
                                                    },
                                                ))
                                                .child(icon_el(IconName::Copy, 13., p.text_secondary))
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .text_color(p.text_secondary)
                                                        .child("复制"),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("rd:export")
                                                .h(px(30.))
                                                .px(px(12.))
                                                .rounded(px(15.))
                                                .bg(alpha_mul(
                                                    p.hover,
                                                    0.4 + 0.6 * btn_hover_export,
                                                ))
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .cursor_pointer()
                                                .on_click(cx.listener(
                                                    |this, _: &ClickEvent, window, cx| {
                                                        this.reader_export_quiet(window, cx);
                                                    },
                                                ))
                                                .on_hover(cx.listener(
                                                    |this, h: &bool, _, cx| {
                                                        this.set_hover_target(
                                                            "rd:export",
                                                            if *h { 1. } else { 0. },
                                                        );
                                                        cx.notify();
                                                    },
                                                ))
                                                .child(icon_el(
                                                    IconName::Download,
                                                    13.,
                                                    p.text_secondary,
                                                ))
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .text_color(p.text_secondary)
                                                        .child("导出到 Quiet"),
                                                ),
                                        ),
                                )
                                .child(body),
                        ),
                ),
        )
    }

    // ---------- 浏览器扩展配对弹层 ----------

    pub fn render_pair_dialog(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        if !self.pair_open {
            return None;
        }
        let p = self.palette;
        // 已连接状态每 800ms 复查一次（配对可能刚发生）。
        let now = Instant::now();
        let stale = self
            .pair_conn_at
            .map(|at| now.duration_since(at).as_millis() > 800)
            .unwrap_or(true);
        if stale {
            self.pair_connected = self.pair_connected_now();
            self.pair_conn_at = Some(now);
        }

        let (code, expires_left, used) = match &self.bridge {
            Some(handle) => {
                let snap = handle.pair_code();
                (Some(snap.code), snap.expires_in.as_secs(), snap.used)
            }
            None => (None, 0, false),
        };
        let code_display = code
            .as_deref()
            .map(|c| {
                if c.len() == 6 {
                    format!("{} {}", &c[..3], &c[3..])
                } else {
                    c.to_string()
                }
            })
            .unwrap_or_else(|| "------".to_string());
        let countdown = if used {
            "配对码已使用，重新生成可再次配对".to_string()
        } else if expires_left == 0 {
            "配对码已过期".to_string()
        } else {
            let m = expires_left / 60;
            let s = expires_left % 60;
            format!("有效期剩余 {m}:{s:02}")
        };
        let connected = self.pair_connected;
        let bridge_error = self.bridge_error.clone();
        let code_for_copy = code.clone();
        let copy_key_hover = self.hover_value("pair:copy");
        let regen_key_hover = self.hover_value("pair:regen");

        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.close_pair_dialog();
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .bg(hsla(0., 0., 0.04, 0.55)),
                )
                .child(
                    v_flex()
                        .relative()
                        .size_full()
                        .items_center()
                        .justify_center()
                        .child(
                            v_flex()
                                .relative()
                                .w(px(380.))
                                .rounded(px(crate::palette::RADIUS_DIALOG))
                                .bg(p.raised)
                                .border_1()
                                .border_color(p.border)
                                .p(px(22.))
                                .gap(px(12.))
                                .shadow(vec![BoxShadow {
                                    color: hsla(0., 0., 0., 0.3),
                                    offset: point(px(0.), px(16.)),
                                    blur_radius: px(44.),
                                    spread_radius: px(0.),
                                    inset: false,
                                }])
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(px(14.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(p.text)
                                                .child("浏览器扩展配对"),
                                        )
                                        .child(
                                            self.overlay_icon_button_tinted(
                                                "pair:close",
                                                IconName::X,
                                                p.text_secondary,
                                                cx,
                                            )
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _, cx| {
                                                    this.close_pair_dialog();
                                                    cx.notify();
                                                },
                                            )),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(p.text_tertiary)
                                        .child("在浏览器扩展弹窗中输入下方 6 位配对码，完成后此扩展即可把图片和文章存进收件箱。"),
                                )
                                .when(bridge_error.is_some(), |d| {
                                    d.child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(p.danger)
                                            .child(bridge_error.clone().unwrap_or_default()),
                                    )
                                })
                                .child(
                                    h_flex()
                                        .items_center()
                                        .gap(px(10.))
                                        .child(
                                            div()
                                                .flex_1()
                                                .h(px(64.))
                                                .rounded(px(12.))
                                                .bg(p.subtle)
                                                .border_1()
                                                .border_color(p.divider)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(px(30.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(if used || expires_left == 0 {
                                                    p.text_tertiary
                                                } else {
                                                    p.text
                                                })
                                                .child(code_display),
                                        )
                                        .child(
                                            div()
                                                .id("pair:copy")
                                                .h(px(32.))
                                                .px(px(12.))
                                                .rounded(px(16.))
                                                .bg(alpha_mul(p.hover, 0.4 + 0.6 * copy_key_hover))
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .cursor_pointer()
                                                .on_click(cx.listener(
                                                    move |this, _: &ClickEvent, _, cx| {
                                                        if let Some(code) = &code_for_copy {
                                                            cx.write_to_clipboard(
                                                                ClipboardItem::new_string(
                                                                    code.clone(),
                                                                ),
                                                            );
                                                            this.show_notice(
                                                                "已复制配对码".into(),
                                                            );
                                                        }
                                                        cx.notify();
                                                    },
                                                ))
                                                .on_hover(cx.listener(
                                                    |this, h: &bool, _, cx| {
                                                        this.set_hover_target(
                                                            "pair:copy",
                                                            if *h { 1. } else { 0. },
                                                        );
                                                        cx.notify();
                                                    },
                                                ))
                                                .child(icon_el(
                                                    IconName::Copy,
                                                    13.,
                                                    p.text_secondary,
                                                ))
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .text_color(p.text_secondary)
                                                        .child("复制"),
                                                ),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            h_flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .child(div().w(px(7.)).h(px(7.)).rounded(px(4.)).bg(
                                                    if connected {
                                                        rgb(0x22C55E).into()
                                                    } else {
                                                        alpha_mul(p.text_tertiary, 0.6)
                                                    },
                                                ))
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .text_color(if connected {
                                                            p.text_secondary
                                                        } else {
                                                            p.text_tertiary
                                                        })
                                                        .child(if connected {
                                                            "已连接：Chrome 扩展"
                                                        } else {
                                                            "未连接"
                                                        }),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("pair:regen")
                                                .h(px(30.))
                                                .px(px(10.))
                                                .rounded(px(15.))
                                                .bg(alpha_mul(
                                                    p.hover,
                                                    0.4 + 0.6 * regen_key_hover,
                                                ))
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .cursor_pointer()
                                                .on_click(cx.listener(
                                                    |this, _: &ClickEvent, _, cx| {
                                                        if let Some(handle) = &this.bridge {
                                                            handle.refresh_pair_code();
                                                        }
                                                        this.pair_conn_at = None;
                                                        cx.notify();
                                                    },
                                                ))
                                                .on_hover(cx.listener(
                                                    |this, h: &bool, _, cx| {
                                                        this.set_hover_target(
                                                            "pair:regen",
                                                            if *h { 1. } else { 0. },
                                                        );
                                                        cx.notify();
                                                    },
                                                ))
                                                .child(icon_el(
                                                    IconName::RotateCcw,
                                                    12.,
                                                    p.text_secondary,
                                                ))
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .text_color(p.text_secondary)
                                                        .child("重新生成"),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(p.text_tertiary)
                                        .child(countdown),
                                ),
                        ),
                ),
        )
    }

    // ---------- 统一右键上下文菜单 ----------

    fn menu_item(
        &self,
        key: &str,
        icon: IconName,
        label: impl Into<String>,
        shortcut: Option<&str>,
        danger: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let hover = self.hover_value(key);
        let fg = if danger { p.danger } else { p.text };
        let icon_fg = if danger { p.danger } else { p.text_secondary };
        let bg = if danger {
            alpha_mul(p.danger, 0.12 * hover)
        } else {
            alpha_mul(p.hover, hover)
        };
        let key_s = key.to_string();
        h_flex()
            .id(key_s.clone())
            .h(px(30.))
            .px(px(9.))
            .gap(px(8.))
            .rounded(px(7.))
            .bg(bg)
            .items_center()
            .cursor_pointer()
            .child(icon_el(icon, 14., icon_fg))
            .child(
                div()
                    .flex_1()
                    .text_size(px(12.5))
                    .text_color(fg)
                    .child(label.into()),
            )
            .children(shortcut.map(|sc| {
                div()
                    .text_size(px(11.))
                    .text_color(p.text_tertiary)
                    .child(sc.to_string())
            }))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(&key_s, if *h { 1. } else { 0. });
                cx.notify();
            }))
    }

    pub fn render_context_menu(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let cm = self.context_menu.clone()?;
        // 正文右键：不是菜单，而是只有「插入」按钮的小胶囊；pos 已是算好的胶囊左上角。
        if let ContextMenuKind::ArticleBlock { article_id, block } = &cm.kind {
            let pill = self.render_block_insert_pill(article_id.clone(), *block, cx);
            return Some(self.context_menu_layer(cm.pos, true, pill, cx));
        }
        let p = self.palette;
        let menu_w = 224.0f32;
        // 预估高度只用于「避开视窗底部」的定位；实际展示高度由可用空间决定，
        // 不再用估算值反向截短菜单。标签区不在右键菜单里，因此只计文件夹。
        let est_h = match &cm.kind {
            ContextMenuKind::Item(_) => context_menu_est_h(
                self.folders.len(),
                self.nav != NavSel::Trash && !self.folders.is_empty(),
                self.nav == NavSel::Trash,
            ),
            ContextMenuKind::Folder { .. } => 176.0,
            ContextMenuKind::Tag(_) => 60.0,
            ContextMenuKind::TrashNav => 60.0,
            // 上方已单独渲染成胶囊。
            ContextMenuKind::ArticleBlock { .. } => return None,
        };
        // 026：右键菜单也进四边 16px 安全区；内容超高时限高滚动。
        let placed = crate::overlay_pos::clamp_into(
            (cm.pos.x.as_f32(), cm.pos.y.as_f32()),
            (menu_w, est_h),
            crate::overlay_pos::Rect::new(0.0, 0.0, self.viewport_w, self.viewport_h),
        );
        let x = placed.x;
        let y = placed.y;
        let max_h = placed.max_height.unwrap_or_else(|| {
            crate::overlay_pos::height_from(
                crate::overlay_pos::Rect::new(0.0, 0.0, self.viewport_w, self.viewport_h),
                y,
            )
            .max(80.0)
        });

        let mut panel = v_flex()
            .id("ctx-menu")
            .w(px(menu_w))
            .max_h(px(max_h))
            .overflow_y_scrollbar()
            .p(px(6.))
            .gap(px(2.))
            .rounded(px(crate::palette::RADIUS_CARD))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());

        match cm.kind {
            ContextMenuKind::Item(primary_id) => {
                let sel_ids = if self.selection.is_empty() {
                    vec![primary_id.clone()]
                } else {
                    self.selection.clone()
                };
                let n = sel_ids.len();
                let is_trash = self.nav == NavSel::Trash;
                let primary_summary = self.items.iter().find(|i| i.id == primary_id).cloned();
                let primary_is_article = primary_summary
                    .as_ref()
                    .map(|i| i.kind == crate::api::ItemKind::Article)
                    .unwrap_or(false);

                if n == 1 {
                    let pid = primary_id.clone();
                    let is_art = primary_summary
                        .as_ref()
                        .map(|i| i.kind == crate::api::ItemKind::Article)
                        .unwrap_or(false);
                    panel = panel.child(
                        self.menu_item(
                            "ctx:preview",
                            if is_art {
                                IconName::BookOpen
                            } else {
                                IconName::Eye
                            },
                            if is_art { "打开阅读" } else { "预览大图" },
                            Some("Space"),
                            false,
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.context_menu = None;
                            if let Some(ix) = this.items.iter().position(|i| i.id == pid) {
                                this.open_any(ix);
                            }
                            cx.notify();
                        })),
                    );
                    if let Some(url) = primary_summary
                        .as_ref()
                        .and_then(|i| i.source_url.clone())
                        .filter(|u| !u.trim().is_empty())
                    {
                        panel = panel.child(
                            self.menu_item(
                                "ctx:open-url",
                                IconName::ExternalLink,
                                "跳回原网页",
                                Some("O"),
                                false,
                                cx,
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.context_menu = None;
                                this.bg.send(Job::OpenUrl(url.clone()));
                                cx.notify();
                            })),
                        );
                    }
                }

                if !is_trash {
                    let ids_quiet = sel_ids.clone();
                    panel = panel.child(
                        self.menu_item(
                            "ctx:quiet",
                            IconName::Send,
                            if n > 1 {
                                format!("导出 {n} 项到 Quiet…")
                            } else {
                                "导出到 Quiet…".into()
                            },
                            None,
                            false,
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.context_menu = None;
                            this.open_quiet_export_dialog(ids_quiet.clone(), window, cx);
                        })),
                    );
                }

                panel = panel.child(div().py(px(3.)).child(sep(&p)));

                let ids_copy = sel_ids.clone();
                let copy_label = if n > 1 {
                    format!("复制 {n} 个文件路径")
                } else if primary_is_article {
                    "复制正文".into()
                } else {
                    "复制原图".into()
                };
                panel = panel.child(
                    self.menu_item(
                        "ctx:copy",
                        IconName::Copy,
                        copy_label,
                        Some("⌘C"),
                        false,
                        cx,
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.context_menu = None;
                        if primary_is_article && ids_copy.len() == 1 {
                            this.clip_reader_copy(cx);
                        } else {
                            this.bg.send(Job::CopyItems(ids_copy.clone()));
                        }
                        cx.notify();
                    })),
                );

                if n == 1 {
                    let pid1 = primary_id.clone();
                    let pid2 = primary_id.clone();
                    panel = panel
                        .child(
                            self.menu_item(
                                "ctx:finder",
                                IconName::FolderOpen,
                                if cfg!(target_os = "macos") {
                                    "在访达中显示"
                                } else {
                                    "在资源管理器中显示"
                                },
                                None,
                                false,
                                cx,
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.context_menu = None;
                                this.bg.send(Job::RevealInFinder(pid1.clone()));
                                cx.notify();
                            })),
                        )
                        .child(
                            self.menu_item(
                                "ctx:open",
                                IconName::ExternalLink,
                                "用默认应用打开",
                                None,
                                false,
                                cx,
                            )
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.context_menu = None;
                                this.bg.send(Job::OpenExternal(pid2.clone()));
                                cx.notify();
                            })),
                        );
                }

                if !primary_is_article {
                    let ids_exp = sel_ids.clone();
                    panel = panel.child(
                        self.menu_item(
                            "ctx:export",
                            IconName::Download,
                            if n > 1 {
                                format!("导出 {n} 张原图…")
                            } else {
                                "导出原图…".into()
                            },
                            None,
                            false,
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.context_menu = None;
                            this.export_items(ids_exp.clone(), cx);
                        })),
                    );
                }

                // 快速归入文件夹（非回收站且有文件夹时展示紧凑列表）
                if !is_trash && !self.folders.is_empty() {
                    panel = panel.child(div().py(px(3.)).child(sep(&p))).child(
                        div()
                            .px(px(9.))
                            .py(px(2.))
                            .child(section_label(
                                if n > 1 {
                                    "将选中项归入文件夹"
                                } else {
                                    "归入文件夹"
                                },
                                &p,
                            )),
                    );
                    let folders = self.folders.clone();
                    let mut flist = v_flex()
                        .id("ctx:folders")
                        .max_h(px(140.))
                        .gap(px(1.))
                        .overflow_y_scrollbar();
                    let mut tree: Vec<(String, String, usize)> = Vec::new();
                    fn walk(
                        folders: &[Folder],
                        parent: Option<&str>,
                        depth: usize,
                        out: &mut Vec<(String, String, usize)>,
                    ) {
                        for f in folders.iter().filter(|f| f.parent.as_deref() == parent) {
                            out.push((f.id.clone(), f.name.clone(), depth));
                            walk(folders, Some(f.id.as_str()), depth + 1, out);
                        }
                    }
                    walk(&folders, None, 0, &mut tree);
                    for (fid, fname, depth) in tree {
                        let key = format!("ctx:mv:{fid}");
                        let hover = self.hover_value(&key);
                        let tint = folder_color(&fid);
                        let ids_mv = sel_ids.clone();
                        flist = flist.child(
                            h_flex()
                                .id(key.clone())
                                .h(px(26.))
                                .pl(px(9.0 + depth as f32 * 12.0))
                                .pr(px(8.))
                                .gap(px(6.))
                                .rounded(px(6.))
                                .bg(alpha_mul(p.hover, hover))
                                .items_center()
                                .cursor_pointer()
                                .child(icon_el(IconName::Folder, 13., tint))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w(px(0.))
                                        .text_size(px(12.))
                                        .text_color(p.text_secondary)
                                        .text_ellipsis()
                                        .child(fname),
                                )
                                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                                    cx.notify();
                                }))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.context_menu = None;
                                    this.add_items_to_folder(ids_mv.clone(), fid.clone(), cx);
                                })),
                        );
                    }
                    panel = panel.child(flist);
                }

                panel = panel.child(div().py(px(3.)).child(sep(&p)));

                if is_trash {
                    let ids_res = sel_ids.clone();
                    let ids_prg = sel_ids.clone();
                    panel = panel
                        .child(
                            self.menu_item("ctx:restore", IconName::RotateCcw, "恢复到图库", None, false, cx)
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.context_menu = None;
                                    this.bg.send(Job::Restore(ids_res.clone()));
                                    this.show_notice("已恢复到图库".into());
                                    cx.notify();
                                })),
                        )
                        .child(
                            self.menu_item("ctx:purge", IconName::Trash, "彻底删除…", Some("⌫"), true, cx)
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.open_confirm_purge_dialog(ids_prg.clone(), cx);
                                })),
                        );
                } else {
                    let ids_del = sel_ids.clone();
                    panel = panel.child(
                        self.menu_item(
                            "ctx:trash",
                            IconName::Trash,
                            if n > 1 {
                                format!("移入回收站 ({n})")
                            } else {
                                "移入回收站".into()
                            },
                            Some("⌫"),
                            true,
                            cx,
                        )
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.context_menu = None;
                            this.trash_items(ids_del.clone(), cx);
                        })),
                    );
                }
            }
            ContextMenuKind::Folder { id, name } => {
                let is_child = self
                    .folders
                    .iter()
                    .find(|f| f.id == id)
                    .and_then(|f| f.parent.as_ref())
                    .is_some();

                let id_sub = id.clone();
                let name_sub = name.clone();
                let id_ren = id.clone();
                let name_ren = name.clone();
                let id_root = id.clone();
                let name_root = name.clone();
                let id_del = id.clone();
                let name_del = name.clone();

                panel = panel
                    .child(
                        self.menu_item("ctx:f:sub", IconName::FolderPlus, "新建子文件夹…", None, false, cx)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.open_new_folder_dialog(
                                    Some(id_sub.clone()),
                                    Some(name_sub.clone()),
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .child(
                        self.menu_item("ctx:f:ren", IconName::Pencil, "重命名…", None, false, cx)
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.open_rename_folder_dialog(
                                    id_ren.clone(),
                                    name_ren.clone(),
                                    window,
                                    cx,
                                );
                            })),
                    )
                    .when(is_child, |d| {
                        d.child(
                            self.menu_item("ctx:f:root", IconName::FolderInput, "移至根目录", None, false, cx)
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.context_menu = None;
                                    this.bg.send(Job::MoveFolder {
                                        id: id_root.clone(),
                                        new_parent: None,
                                    });
                                    this.show_notice(format!("已将「{name_root}」移至根目录"));
                                    cx.notify();
                                })),
                        )
                    })
                    .child(div().py(px(3.)).child(sep(&p)))
                    .child(
                        self.menu_item("ctx:f:del", IconName::Trash, "删除文件夹…", None, true, cx)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.open_confirm_delete_folder_dialog(
                                    id_del.clone(),
                                    name_del.clone(),
                                    cx,
                                );
                            })),
                    );
            }
            ContextMenuKind::Tag(name) => {
                let tag_name = name.clone();
                panel = panel.child(
                    self.menu_item("ctx:t:del", IconName::Trash, "删除标签…", None, true, cx)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.open_confirm_delete_tag_dialog(tag_name.clone(), cx);
                        })),
                );
            }
            ContextMenuKind::TrashNav => {
                panel = panel.child(
                    self.menu_item("ctx:empty-trash", IconName::Trash, "清空回收站…", None, true, cx)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.open_confirm_empty_trash_dialog(cx);
                        })),
                );
            }
            // 上方已单独渲染成胶囊。
            ContextMenuKind::ArticleBlock { .. } => {}
        }

        Some(self.context_menu_layer(point(px(x), px(y)), false, panel, cx))
    }

    /// 正文右键「插入」胶囊：外观同划词胶囊下层，点「插入」打开插入弹窗（默认段落后）。
    fn render_block_insert_pill(
        &mut self,
        article_id: crate::api::ItemId,
        block: (usize, usize),
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        action_pill_shell(&p)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(insert_action_button("ctx:ab:insert", &p).on_click(cx.listener(
                move |this, _: &ClickEvent, window, cx| {
                    this.insert_at_article_block(&article_id, block, window, cx);
                },
            )))
    }

    /// 右键菜单的全窗遮罩层：点别处（左 / 右键）关闭，`content` 放在 `origin`。
    ///
    /// 正文右键胶囊随正文滚动失效（`close_on_scroll`）：遮罩上滚动即关闭；其它菜单只拦截滚动。
    fn context_menu_layer(
        &mut self,
        origin: Point<Pixels>,
        close_on_scroll: bool,
        content: impl IntoElement,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut layer = div()
            .absolute()
            .inset_0()
            .occlude()
            .on_scroll(cx.listener(move |this, _: &ScrollEvent, _, cx| {
                cx.stop_propagation();
                if close_on_scroll {
                    this.context_menu = None;
                    cx.notify();
                }
            }));
        // 左键、右键点在外面都关闭（中键不关）。
        for button in [MouseButton::Left, MouseButton::Right] {
            layer = layer.on_mouse_down(
                button,
                cx.listener(|this, _, _, cx| {
                    this.context_menu = None;
                    cx.notify();
                }),
            );
        }
        layer.child(div().absolute().left(origin.x).top(origin.y).child(content))
    }

    // ---------- 统一弹窗（新建/重命名/确认删除/回收站） ----------

    pub fn render_dialog(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let d = self.dialog.as_ref()?;
        let p = self.palette;
        let prog = d.anim.value.clamp(0.0, 1.0);
        let input = d.input.clone();

        let (title, subtitle, confirm_label, danger) = match &d.kind {
            DialogKind::NewFolder { parent_name, .. } => (
                match parent_name {
                    Some(pn) => format!("在「{pn}」下新建子文件夹"),
                    None => "新建文件夹".to_string(),
                },
                None,
                "创建",
                false,
            ),
            DialogKind::NewTag => ("新建标签".to_string(), None, "创建", false),
            DialogKind::ConfirmDeleteTag { name } => (
                format!("删除标签「#{name}」？"),
                Some("仅从当前空间及对应条目中移除该标签，不会删除任何文章或图片。".to_string()),
                "确认删除",
                true,
            ),
            DialogKind::RenameFolder { .. } => ("重命名文件夹".to_string(), None, "保存", false),
            DialogKind::ConfirmDeleteFolder { name, .. } => (
                format!("删除文件夹「{name}」？"),
                Some("仅删除该文件夹及子文件夹结构，里面的素材图片仍保留在「全部」图库中。".to_string()),
                "确认删除",
                true,
            ),
            DialogKind::ConfirmEmptyTrash => (
                "确认清空回收站？".to_string(),
                Some("回收站内的所有素材原图将被永久删除，此操作不可撤销。".to_string()),
                "永久清空",
                true,
            ),
            DialogKind::ConfirmPurge(ids) => (
                format!("永久删除选中的 {} 项素材？", ids.len()),
                Some("所选原图文件将从磁盘彻底移除，无法恢复。".to_string()),
                "永久删除",
                true,
            ),
        };

        let cancel_key = "dlg:cancel";
        let cancel_hover = self.hover_value(cancel_key);
        let ok_key = "dlg:confirm";
        let ok_hover = self.hover_value(ok_key);
        let ok_bg = if danger {
            mix(p.danger, white(), 0.08 * ok_hover)
        } else {
            mix(p.accent, white(), 0.08 * ok_hover)
        };

        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .flex()
                .items_center()
                .justify_center()
                .bg(hsla(0., 0., 0., 0.24 * prog))
                .child(
                    v_flex()
                        .w(px(372.))
                        .max_h(px((self.viewport_h - 32.0).max(180.0)))
                        .p(px(20.))
                        .gap(px(12.))
                        .rounded(px(crate::palette::RADIUS_DIALOG))
                        .bg(p.raised)
                        .border_1()
                        .border_color(p.border)
                        .shadow(popup_shadow(p.is_dark))
                        .occlude()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .opacity(prog)
                        .mt(px(8.0 * (1.0 - prog)))
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(px(15.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text)
                                .child(title),
                        )
                        // 026：标题与按钮常驻，中间内容区独立滚动。
                        .child(
                            v_flex()
                                .flex_1()
                                .min_h(px(0.))
                                .max_h(px((self.viewport_h - 150.0).max(80.0)))
                                .overflow_y_scrollbar()
                                .gap(px(12.))
                                .children(subtitle.map(|sub| {
                                    div()
                                        .text_size(px(12.5))
                                        .text_color(p.text_secondary)
                                        .child(sub)
                                }))
                                .children(input.map(|inp| Input::new(&inp))),
                        )
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .pt(px(4.))
                                .gap(px(8.))
                                .justify_end()
                                .child(
                                    div()
                                        .id(cancel_key)
                                        .h(px(30.))
                                        .px(px(14.))
                                        .rounded(px(8.))
                                        .bg(mix(p.subtle, p.hover, cancel_hover))
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .text_size(px(12.5))
                                        .text_color(p.text_secondary)
                                        .child("取消")
                                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                            this.set_hover_target(
                                                "dlg:cancel",
                                                if *h { 1. } else { 0. },
                                            );
                                            cx.notify();
                                        }))
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.cancel_dialog(cx);
                                        })),
                                )
                                .child(
                                    div()
                                        .id(ok_key)
                                        .h(px(30.))
                                        .px(px(14.))
                                        .rounded(px(8.))
                                        .bg(ok_bg)
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(white())
                                        .child(confirm_label)
                                        .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                            this.set_hover_target(
                                                "dlg:confirm",
                                                if *h { 1. } else { 0. },
                                            );
                                            cx.notify();
                                        }))
                                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                            this.confirm_dialog(cx);
                                        })),
                                ),
                        ),
                ),
        )
    }

    // ---------- 欢迎页 / 库切换 ----------

    fn welcome_btn(
        &self,
        key: &str,
        label: &str,
        primary: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let hover = self.hover_value(key);
        let (bg, fg) = if primary {
            (mix(p.accent, white(), 0.08 * hover), white())
        } else {
            (mix(p.subtle, p.hover, hover), p.text)
        };
        let key = key.to_string();
        div()
            .id(key.clone())
            .h(px(32.))
            .px(px(14.))
            .rounded(px(9.))
            .bg(bg)
            .flex()
            .items_center()
            .cursor_pointer()
            .text_size(px(13.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .child(label.to_string())
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(&key, if *h { 1. } else { 0. });
                cx.notify();
            }))
    }

    pub fn render_welcome(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let (can_cancel, prog, busy, error) = {
            let w = self.welcome.as_ref()?;
            (
                w.can_cancel,
                w.anim.value.clamp(0.0, 1.0),
                w.busy,
                w.error.clone(),
            )
        };
        // 首次建库 / 当前无可用库：整窗左右对开满幅出血引导页。
        // 应用内主动切换库（can_cancel）仍走下方原有 440px 轻量弹窗。
        if is_first_run_onboarding(can_cancel) {
            return Some(self.render_first_run_onboarding(cx));
        }
        let p = self.palette;
        let recent: Vec<String> = self.settings.recent.clone();
        let current = self.lib.as_ref().map(|l| l.name.clone());

        let mut card = v_flex()
            .w(px(440.))
            .p(px(24.))
            .gap(px(12.))
            .rounded(px(crate::palette::RADIUS_DIALOG))
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .opacity(prog)
            .mt(px(10.0 * (1.0 - prog)))
            .child(
                v_flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .child("Fullfold"),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(p.text_tertiary)
                            .child("本地优先的视觉灵感库 · 选择一个文件夹作为图库"),
                    ),
            );

        if let Some(name) = current {
            card = card.child(
                div()
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(8.))
                    .bg(p.subtle)
                    .text_size(px(12.))
                    .text_color(p.text_secondary)
                    .child(format!("当前图库：{name}")),
            );
        }

        if busy {
            card = card.child(
                div()
                    .text_size(px(13.))
                    .text_color(p.text_secondary)
                    .child("正在打开图库…（大库首次建索引需要几秒）"),
            );
        } else {
            card = card.child(
                h_flex()
                    .gap(px(8.))
                    .child(
                        self.welcome_btn("wc:new", "新建图库", true, cx)
                            .on_click(cx.listener(|_this, _: &ClickEvent, _window, cx| {
                                cx.spawn(async move |this, cx| {
                                    let Some(handle) = rfd::AsyncFileDialog::new()
                                        .set_title("选择新图库文件夹")
                                        .pick_folder()
                                        .await
                                    else {
                                        return;
                                    };
                                    let path = handle.path().to_path_buf();
                                    let _ = this.update(cx, |this, cx| {
                                        if let Some(w) = &mut this.welcome {
                                            w.busy = true;
                                            w.error = None;
                                        }
                                        this.bg.send(Job::Open { path });
                                        cx.notify();
                                    });
                                })
                                .detach();
                            })),
                    )
                    .child(
                        self.welcome_btn("wc:open", "打开已有库", false, cx)
                            .on_click(cx.listener(|_this, _: &ClickEvent, _window, cx| {
                                cx.spawn(async move |this, cx| {
                                    let Some(handle) = rfd::AsyncFileDialog::new()
                                        .set_title("选择已有图库文件夹")
                                        .pick_folder()
                                        .await
                                    else {
                                        return;
                                    };
                                    let path = handle.path().to_path_buf();
                                    let _ = this.update(cx, |this, cx| {
                                        if let Some(w) = &mut this.welcome {
                                            w.busy = true;
                                            w.error = None;
                                        }
                                        this.bg.send(Job::Open { path });
                                        cx.notify();
                                    });
                                })
                                .detach();
                            })),
                    ),
            );
            if can_cancel {
                card = card.child(
                    h_flex()
                        .gap(px(8.))
                        .child(
                            self.welcome_btn("wc:rescan", "重新扫描库", false, cx)
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.close_welcome();
                                    this.show_notice("正在重新扫描图库…".into());
                                    this.bg.send(Job::Rescan);
                                    cx.notify();
                                })),
                        )
                        .child(
                            self.welcome_btn("wc:cancel", "关闭", false, cx)
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.close_welcome();
                                    cx.notify();
                                })),
                        ),
                );
            }
        }

        if let Some(err) = error {
            card = card.child(div().text_size(px(12.)).text_color(p.danger).child(err));
        }

        if !recent.is_empty() {
            card = card.child(section_label("最近打开", &p));
            let mut list = v_flex()
                .id("wc:recent-list")
                .gap(px(2.))
                .max_h(px(180.))
                .overflow_y_scrollbar();
            for r in recent {
                let key = format!("wc:recent:{r}");
                let hover = self.hover_value(&key);
                let r2 = r.clone();
                list = list.child(
                    div()
                        .id(key.clone())
                        .h(px(30.))
                        .px(px(8.))
                        .rounded(px(7.))
                        .bg(alpha_mul(p.hover, hover))
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .text_size(px(12.))
                        .text_color(p.text_secondary)
                        .text_ellipsis()
                        .child(r.clone())
                        .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                            this.set_hover_target(&key, if *h { 1. } else { 0. });
                            cx.notify();
                        }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Some(w) = &mut this.welcome {
                                w.busy = true;
                                w.error = None;
                            }
                            this.bg.send(Job::Open {
                                path: PathBuf::from(r2.clone()),
                            });
                            cx.notify();
                        })),
                );
            }
            card = card.child(list);
        }

        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .flex()
                .items_center()
                .justify_center()
                .bg(hsla(0., 0., 0., 0.24 * prog))
                .child(card.occlude().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())),
        )
    }

    pub fn render_drag_overlay(&mut self, n: usize) -> Option<Div> {
        if n == 0 {
            return None;
        }
        let p = self.palette;
        let msg = if let Some(fid) = self.current_folder_id() {
            let fname = self
                .folders
                .iter()
                .find(|f| f.id == fid)
                .map(|f| f.name.clone())
                .unwrap_or_else(|| "当前文件夹".into());
            format!("松开以导入 {n} 个项目到「{fname}」")
        } else {
            format!("松开以导入 {n} 个项目到图库（或直接拖到左侧任意文件夹）")
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(hsla(0., 0., 0., 0.14))
                .child(
                    div()
                        .px(px(24.))
                        .py(px(16.))
                        .rounded(px(14.))
                        .bg(p.raised)
                        .border_2()
                        .border_color(p.accent)
                        .shadow(popup_shadow(p.is_dark))
                        .text_size(px(13.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text)
                        .child(msg),
                ),
        )
    }
}

/// 视频控制条外层：居中、吞掉按下事件（避免触发背景拖动/关闭）。
fn video_bar_row() -> Div {
    h_flex()
        .w_full()
        .h(px(48.))
        .justify_center()
        .items_center()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// 右键菜单的实际渲染项高度估算：顶部 6 行动作、可选文件夹区、底部分隔与动作。
/// 仅用于贴边定位，不用于限制真实高度。
fn context_menu_est_h(folder_count: usize, has_folder_section: bool, trash: bool) -> f32 {
    let mut h = 240.0;
    if has_folder_section {
        h += 24.0 + folder_count.min(5) as f32 * 26.0;
    }
    h + if trash { 64.0 } else { 32.0 }
}

#[cfg(test)]
mod tests {
    use super::context_menu_est_h;

    #[::core::prelude::v1::test]
    fn empty_folder_menu_estimate_never_caps_large_window() {
        let est = context_menu_est_h(0, false, false);
        assert!(est < 400.0, "0 文件夹时估算不应异常膨胀：{est}");
        // 900 高窗口、光标 y=100：可用高度 784，绝不能被 220/估算值截断。
        let available = crate::overlay_pos::height_from(
            crate::overlay_pos::Rect::new(0.0, 0.0, 900.0, 900.0),
            100.0,
        );
        assert_eq!(available, 784.0);
        assert!(available > est);
    }

    #[::core::prelude::v1::test]
    fn folder_section_grows_with_visible_rows() {
        assert!(context_menu_est_h(5, true, false) > context_menu_est_h(0, false, false));
        assert_eq!(
            context_menu_est_h(5, true, false),
            context_menu_est_h(50, true, false),
            "文件夹列表封顶 5 行估算"
        );
    }
}
