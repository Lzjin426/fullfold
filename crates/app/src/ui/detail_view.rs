//! 图库第 2 层：内嵌详情工作区（顶部工具栏 + 中央画布 + 底部胶片条）。
//!
//! 只替换图库中间内容区，左侧栏与右侧检查器保持现有实现不变；所有颜色取自
//! `palette.rs`，视频画面复用 `video_overlay` 的舞台回填，保证 `video_viewport`
//! 与原生子 WebView 对齐。

use crate::api::{ItemKind, ItemSummary};
use crate::palette::{alpha_mul, hex_to_hsla, inner_border_radius, mix};
use crate::ui::widgets::{icon_el, popup_shadow};
use crate::{AppView, PreviewAssetState, PreviewMode};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::ops::Range;
use std::time::Instant;

/// 胶片条左右各保留的缩略图数量（当前项 + 前后各 24 = 最多 49 个）。
pub(crate) const FILMSTRIP_RADIUS: usize = 24;

/// 详情顶栏左右安全区：macOS 红绿灯随侧栏收起侵入左侧；Windows 收起检查器后
/// 右上角窗口控制区会盖住详情按钮。返回 `(left_pad, right_pad)`。
pub(crate) fn detail_toolbar_pads(is_mac: bool, sidebar_w: f32, inspector_open: bool) -> (f32, f32) {
    let left = if is_mac {
        (crate::MAC_TRAFFIC_LIGHT_SAFE_W - sidebar_w.max(0.0)).max(14.0)
    } else {
        14.0
    };
    let right = if !is_mac && !inspector_open {
        crate::WINDOW_CONTROLS_W
    } else {
        14.0
    };
    (left, right)
}

/// 空格按下时的目标动作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpacePress {
    Ignore,
    CloseQuickLook,
    ToggleVideo,
    Open(usize),
}

/// 空格松开后的动作：短按保留快看，长按回图库。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpaceRelease {
    Ignore,
    Keep,
    Close,
}

/// 空格按下状态机：长按连发/按住期间一律吞掉；快看图片再按关闭、视频播放暂停；
/// 详情图片不响应、视频播放暂停；无浮层时优先已选，其次悬停。
pub(crate) fn space_press_action(
    mode: Option<PreviewMode>,
    selected: Option<usize>,
    hovered: Option<usize>,
    len: usize,
    is_held: bool,
    hold_pending: bool,
    video_open: bool,
) -> SpacePress {
    if is_held || hold_pending {
        return SpacePress::Ignore;
    }
    match mode {
        Some(PreviewMode::QuickLook) if video_open => SpacePress::ToggleVideo,
        Some(PreviewMode::QuickLook) => SpacePress::CloseQuickLook,
        Some(PreviewMode::Detail) if video_open => SpacePress::ToggleVideo,
        Some(PreviewMode::Detail | PreviewMode::StandaloneVideo) => SpacePress::Ignore,
        None => selected
            .filter(|ix| *ix < len)
            .or_else(|| hovered.filter(|ix| *ix < len))
            .map(SpacePress::Open)
            .unwrap_or(SpacePress::Ignore),
    }
}

/// 空格松开状态机：本次按下打开快看且持续 >=300ms 才关闭。
pub(crate) fn space_release_action(opened_at: Option<Instant>, now: Instant) -> SpaceRelease {
    let Some(started) = opened_at else {
        return SpaceRelease::Ignore;
    };
    if now.saturating_duration_since(started) >= std::time::Duration::from_millis(300) {
        SpaceRelease::Close
    } else {
        SpaceRelease::Keep
    }
}

/// 胶片条窗口：当前项前后各 `radius` 张，当前项始终在窗口内。
pub(crate) fn filmstrip_window(len: usize, current: usize, radius: usize) -> Range<usize> {
    if len == 0 || current >= len {
        return 0..0;
    }
    // 固定窗口张数：靠近首尾时向另一侧补满，切换时胶片条宽度不跳。
    let count = (radius.saturating_mul(2).saturating_add(1)).min(len);
    let start = current.saturating_sub(radius).min(len - count);
    start..start + count
}

impl AppView {
    /// QuickLook/Detail 共用的原图内容：就绪图、加载提示、真实丢失兜底、示范色卡。
    pub(crate) fn preview_asset_card(
        &self,
        item: &ItemSummary,
        state: PreviewAssetState,
        radius: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        match state {
            PreviewAssetState::Ready(path) => div()
                .size_full()
                .child(
                    img(path.as_path())
                        .size_full()
                        .rounded(px(radius))
                        .object_fit(ObjectFit::Contain)
                        .image_cache(&self.image_cache),
                ),
            PreviewAssetState::Loading => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(p.text_tertiary)
                        .child("正在加载原图…"),
                )
                .into(),
            PreviewAssetState::Missing(reason) => {
                let id = item.id.clone();
                v_flex()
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
                            .child("原图文件丢失"),
                    )
                    .child(
                        div()
                            .max_w(px(320.))
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .text_center()
                            .child(reason),
                    )
                    .child(
                        div()
                            .id(format!("preview:locate:{}", item.id))
                            .mt(px(2.))
                            .h(px(28.))
                            .px(px(10.))
                            .rounded(px(7.))
                            .bg(p.subtle)
                            .border_1()
                            .border_color(p.border)
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .cursor_pointer()
                            .text_size(px(11.5))
                            .text_color(p.text_secondary)
                            .child(icon_el(IconName::FolderOpen, 12., p.text_secondary))
                            .child("定位文件")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                                this.bg
                                    .send(crate::bg::Job::RevealInFinder(id.clone()));
                            })),
                    )
                    .into()
            }
            PreviewAssetState::Placeholder => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .child(
                    v_flex()
                        .items_center()
                        .gap(px(5.))
                        .px(px(14.))
                        .py(px(9.))
                        .rounded(px(8.))
                        .bg(alpha_mul(p.canvas, 0.78))
                        .border_1()
                        .border_color(alpha_mul(p.border, 0.7))
                        .child(
                            div()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_secondary)
                                .child("示范图库素材"),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(p.text_tertiary)
                                .child("无本地原图，仅用于界面演示"),
                        ),
                )
                .into(),
        }
    }

    pub(crate) fn render_detail_view(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let Some((index, zoom, pan, actual)) = self
            .overlay
            .as_ref()
            .filter(|ov| ov.mode == PreviewMode::Detail)
            .map(|ov| (ov.index, ov.zoom, ov.pan, ov.actual))
        else {
            return div();
        };
        let Some(item) = self.items.get(index).cloned() else {
            self.overlay = None;
            return div();
        };
        let total = self.items.len();
        let is_video = item.kind == ItemKind::Video;
        let title = item.title.clone();
        let counter = format!("{} / {}", index + 1, total);
        let id_fav = item.id.clone();
        let id_copy = item.id.clone();
        let id_reveal = item.id.clone();
        let favorite = item.favorite;

        let back = self
            .detail_icon_button("detail:back", IconName::ChevronLeft, false, false, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.close_preview();
                cx.notify();
            }));
        let title_block = h_flex()
            .flex_1()
            .min_w(px(0.))
            .h_full()
            .gap(px(8.))
            .items_center()
            // 标题与剩余空白可拖窗；返回/工具按钮各自独立，不再用全铺拖窗层盖住点击。
            .window_control_area(WindowControlArea::Drag)
            .child(
                div()
                    .text_size(px(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.text)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(title.clone()),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(p.text_tertiary)
                    .flex_shrink_0()
                    .child(counter.clone()),
            );

        let fit_btn = self
            .detail_text_button("detail:fit", "适应", !actual, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(ov) = &mut this.overlay {
                    ov.actual = false;
                    ov.zoom = 1.0;
                    ov.pan = point(px(0.), px(0.));
                }
                cx.notify();
            }));
        let actual_btn = self
            .detail_text_button("detail:actual", "1:1", actual, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                // 1:1 是幂等动作，重复点击不会切回「适应」。
                if let Some(ov) = &mut this.overlay {
                    ov.actual = true;
                    ov.zoom = 1.0;
                    ov.pan = point(px(0.), px(0.));
                }
                cx.notify();
            }));
        let fav_btn = self
            .detail_icon_button(
                "detail:fav",
                IconName::Star,
                favorite,
                false,
                cx,
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.toggle_favorite_for(vec![id_fav.clone()], cx);
            }));
        let copy_btn = self
            .detail_icon_button("detail:copy", IconName::Copy, false, false, cx)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                this.bg.send(crate::bg::Job::CopyItems(vec![id_copy.clone()]));
            }));
        let reveal_btn = self
            .detail_icon_button("detail:reveal", IconName::FolderOpen, false, false, cx)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                this.bg
                    .send(crate::bg::Job::RevealInFinder(id_reveal.clone()));
            }));
        let delete_btn = self
            .detail_icon_button("detail:delete", IconName::Trash, false, true, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                // 与 GPUI Delete 快捷键共用同一条删除/顺延路径。
                this.delete_current_preview_item(cx);
            }));

        let zoom_pct = (zoom * 100.0).round().max(1.0) as u32;
        let zoom_out = self
            .detail_icon_button("detail:zoom-out", IconName::ZoomOut, false, false, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(ov) = &mut this.overlay {
                    // 保持当前适应/1:1 模式，只改倍率，避免从 1:1 跳回适应。
                    ov.zoom = (ov.zoom * 0.9).clamp(0.25, 4.0);
                }
                cx.notify();
            }));
        let zoom_pill = div()
            .id("detail:zoom-pill")
            .h(px(24.))
            .px(px(6.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .cursor_pointer()
            .text_size(px(11.5))
            .text_color(p.text_secondary)
            .child(format!("{zoom_pct}%"))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(ov) = &mut this.overlay {
                    ov.actual = false;
                    ov.zoom = 1.0;
                    ov.pan = point(px(0.), px(0.));
                }
                cx.notify();
            }));
        let zoom_in = self
            .detail_icon_button("detail:zoom-in", IconName::ZoomIn, false, false, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(ov) = &mut this.overlay {
                    ov.zoom = (ov.zoom * 1.1).clamp(0.25, 4.0);
                }
                cx.notify();
            }));

        let inspector_open = !self.inspector_state.collapsed();
        let inspector_btn = self
            .detail_icon_button(
                "detail:inspector",
                if inspector_open {
                    IconName::PanelRight
                } else {
                    IconName::PanelRightClose
                },
                inspector_open,
                false,
                cx,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.toggle_inspector();
                cx.notify();
            }));
        let close_btn = self
            .detail_icon_button("detail:close", IconName::X, false, false, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.close_preview();
                cx.notify();
            }));

        let mut center_tools = h_flex()
            .h(px(30.))
            .px(px(3.))
            .gap(px(2.))
            .rounded(px(9.))
            .bg(p.subtle)
            .border_1()
            .border_color(p.border)
            .items_center();
        if !is_video {
            center_tools = center_tools
                .child(fit_btn)
                .child(actual_btn)
                .child(div().w(px(1.)).h(px(14.)).mx(px(2.)).bg(p.divider));
        }
        center_tools = center_tools
            .child(fav_btn)
            .child(copy_btn)
            .child(reveal_btn)
            .child(delete_btn);

        let (left_pad, right_pad) = detail_toolbar_pads(
            cfg!(target_os = "macos"),
            self.sidebar_spring.value.max(0.0),
            inspector_open,
        );
        let toolbar = h_flex()
            .flex_shrink_0()
            .relative()
            .h(px(52.))
            .pl(px(left_pad))
            .pr(px(right_pad))
            .gap(px(10.))
            .items_center()
            .justify_between()
            .bg(p.canvas)
            .border_b_1()
            .border_color(p.divider)
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .gap(px(6.))
                    .items_center()
                    .child(back)
                    .child(title_block),
            )
            .child(center_tools)
            .child(
                h_flex()
                    .gap(px(4.))
                    .items_center()
                    .when(!is_video, |d| {
                        d.child(zoom_out)
                            .child(zoom_pill)
                            .child(zoom_in)
                            .child(div().w(px(1.)).h(px(16.)).mx(px(2.)).bg(p.divider))
                    })
                    .child(inspector_btn)
                    .child(close_btn),
            );

        let detail_h = self.viewport_h.max(300.0);
        let stage_bg = if p.is_dark {
            mix(p.canvas, p.raised, 0.55)
        } else {
            p.canvas
        };
        let canvas_h = (detail_h - 52.0 - 76.0).max(120.0);
        let canvas_w = (self.content_w - 1.0).max(240.0);
        // 只有放大到超过画布才允许拖拽；视频交给原生播放器，不接滚轮/拖拽。
        let can_pan = if is_video {
            false
        } else {
            let img_w = item.width.max(1) as f32;
            let img_h = item.height.max(1) as f32;
            let max_w = (canvas_w - 112.0).max(120.0);
            let max_h = (canvas_h - 72.0).max(100.0);
            let fit = (max_w / img_w).min(max_h / img_h).max(0.001);
            let scale = if actual { zoom } else { fit * zoom };
            img_w * scale > canvas_w + 0.5 || img_h * scale > canvas_h + 0.5
        };
        let mut canvas = div()
            .relative()
            .h(px(canvas_h))
            .min_h(px(0.))
            .overflow_hidden()
            .bg(stage_bg)
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                if is_video {
                    return;
                }
                if let Some(ov) = &mut this.overlay {
                    let dy = match ev.delta {
                        ScrollDelta::Lines(d) => d.y,
                        ScrollDelta::Pixels(d) => d.y.as_f32() / 40.0,
                    };
                    ov.zoom = (ov.zoom * (1.0 + dy * 0.08)).clamp(0.25, 4.0);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    if is_video || !can_pan {
                        return;
                    }
                    if let Some(ov) = &mut this.overlay {
                        ov.drag = Some(ev.position);
                        ov.dragged = false;
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                if is_video || !can_pan {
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
                    }
                    cx.notify();
                }),
            );

        if is_video {
            // 用弹簧当前值而不是最终值：动画期间 WebView2 才能跟侧栏一起平移，不左跳。
            let sidebar_w = self.sidebar_spring.value.max(0.0);
            let pad = 22.0;
            let max_w = (canvas_w - pad * 2.0).max(200.0);
            let max_h = (canvas_h - pad * 2.0).max(120.0);
            let aspect = (item.width.max(1) as f32 / item.height.max(1) as f32)
                .clamp(0.2, 5.0);
            let mut block_w = max_w;
            let mut block_h = block_w / aspect;
            if block_h > max_h {
                block_h = max_h;
                block_w = block_h * aspect;
            }
            let stage_x = (canvas_w - block_w) * 0.5;
            let stage_y = (canvas_h - block_h) * 0.5;
            canvas = canvas.child(
                self.render_gallery_video_stage(
                    stage_x,
                    stage_y,
                    sidebar_w + stage_x,
                    52.0 + stage_y,
                    block_w,
                    block_h,
                    window.scale_factor(),
                    cx,
                )
                .unwrap_or_else(|| div().into_any_element()),
            );
        } else {
            let img_w = item.width.max(1) as f32;
            let img_h = item.height.max(1) as f32;
            let pad_x = 56.0;
            let pad_y = 36.0;
            let max_w = (canvas_w - pad_x * 2.0).max(120.0);
            let max_h = (canvas_h - pad_y * 2.0).max(100.0);
            let fit = (max_w / img_w).min(max_h / img_h).max(0.001);
            let scale = if actual { zoom } else { fit * zoom };
            let block_w = (img_w * scale).max(40.0);
            let block_h = (img_h * scale).max(40.0);
            let asset = self.preview_asset_state(index);
            // 真实图片自己铺满整块；只有加载/缺失/示范态才需要占位底色，
            // 否则外层直角底色会从图片圆角外缘透出来。
            let image_bg = if matches!(&asset, PreviewAssetState::Ready(_)) {
                crate::palette::transparent()
            } else {
                mix(
                    item.palette
                        .first()
                        .map(|c| crate::palette::hex_to_hsla(c))
                        .unwrap_or(p.subtle),
                    item.palette
                        .get(2)
                        .map(|c| crate::palette::hex_to_hsla(c))
                        .unwrap_or(p.subtle),
                    0.25,
                )
            };
            let mut image_box = div()
                .relative()
                .w(px(block_w))
                .h(px(block_h))
                .left(pan.x)
                .top(pan.y)
                .rounded(px(6.))
                .bg(image_bg)
                .id("detail:image")
                .border_1()
                .border_color(p.card_border)
                .shadow(popup_shadow(p.is_dark))
                .overflow_hidden()
                .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                    if ev.click_count() >= 2 {
                        if let Some(ov) = &mut this.overlay {
                            // 双击在 1x 与 2x 之间切换，不改变「适应/实际大小」。
                            ov.zoom = if (ov.zoom - 1.0).abs() < 0.15 {
                                2.0
                            } else {
                                1.0
                            };
                            ov.actual = false;
                            ov.pan = point(px(0.), px(0.));
                        }
                        cx.notify();
                    }
                }));
            image_box = image_box.child(self.preview_asset_card(
                &item,
                asset,
                inner_border_radius(6.0, 1.0),
                cx,
            ));
            canvas = canvas
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(image_box),
                );
        }

        let mut nav_btn = |id: &'static str, icon: IconName, delta: isize| {
            self.detail_icon_button(id, icon, false, false, cx)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.preview_step(delta, cx);
                }))
        };
        canvas = canvas
            .child(
                div()
                    .absolute()
                    .left(px(12.))
                    .top(px(0.))
                    .bottom(px(0.))
                    .flex()
                    .items_center()
                    .child(nav_btn("detail:prev", IconName::ChevronLeft, -1)),
            )
            .child(
                div()
                    .absolute()
                    .right(px(12.))
                    .top(px(0.))
                    .bottom(px(0.))
                    .flex()
                    .items_center()
                    .child(nav_btn("detail:next", IconName::ChevronRight, 1)),
            );

        // 只渲染当前窗口，数量按可用宽度计算；当前位置始终在窗口中央。
        let visible = ((self.content_w / 64.0).floor() as usize).max(1);
        let radius = ((visible.saturating_sub(1) / 2).max(2)).min(FILMSTRIP_RADIUS);
        let range = filmstrip_window(total, index, radius);
        let strip_items: Vec<(usize, ItemSummary)> = range
            .clone()
            .filter_map(|ix| self.items.get(ix).cloned().map(|item| (ix, item)))
            .collect();
        let mut strip = h_flex()
            .flex_shrink_0()
            .h(px(76.))
            .px(px(14.))
            .py(px(8.))
            .gap(px(8.))
            .items_center()
            .justify_center()
            .bg(p.canvas)
            .border_t_1()
            .border_color(p.divider)
            .overflow_hidden()
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                let delta = match ev.delta {
                    ScrollDelta::Lines(d) if d.x.abs() >= d.y.abs() => d.x,
                    ScrollDelta::Lines(d) => d.y,
                    ScrollDelta::Pixels(d) if d.x.abs() >= d.y.abs() => d.x.as_f32() / 40.0,
                    ScrollDelta::Pixels(d) => d.y.as_f32() / 40.0,
                };
                if delta.abs() > 0.01 {
                    this.preview_step(if delta > 0.0 { 1 } else { -1 }, cx);
                    cx.notify();
                }
            }));
        for (ix, summary) in strip_items {
            let selected = ix == index;
            let video = summary.kind == ItemKind::Video;
            let thumb = self.thumb_for(&summary.id, 128);
            let cell_bg = summary
                .palette
                .first()
                .map(|color| hex_to_hsla(color))
                .unwrap_or(p.subtle);
            let mut cell = div()
                .id(format!("film:{ix}"))
                .relative()
                .w(px(56.))
                .h(px(56.))
                .flex_shrink_0()
                .rounded(px(7.))
                .overflow_hidden()
                .border_2()
                .border_color(if selected { p.accent } else { crate::palette::transparent() })
                .when(thumb.is_none(), |d| d.bg(cell_bg))
                .cursor_pointer()
                .when(selected, |d| d.shadow(popup_shadow(p.is_dark)));
            if let Some(path) = thumb {
                cell = cell.child(
                    img(path.as_path())
                        .size_full()
                        .rounded(px(inner_border_radius(7.0, 2.0)))
                        .object_fit(ObjectFit::Cover)
                        .image_cache(&self.image_cache),
                );
            }
            if video {
                cell = cell.child(
                    div()
                        .absolute()
                        .right(px(3.))
                        .bottom(px(3.))
                        .w(px(14.))
                        .h(px(14.))
                        .rounded(px(7.))
                        .bg(hsla(0., 0., 0., 0.72))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon_el(IconName::Play, 7., white())),
                );
            }
            strip = strip.child(cell.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.open_detail(ix, cx);
            })));
        }

        v_flex()
            .relative()
            .flex_1()
            .min_w(px(0.))
            .h(px(detail_h))
            .bg(p.canvas)
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| {
                if let Some(ov) = &mut this.overlay {
                    ov.drag = None;
                }
                cx.notify();
            }))
            .child(toolbar)
            .child(canvas)
            .child(strip)
    }

    fn detail_icon_button(
        &self,
        key: &'static str,
        icon: IconName,
        active: bool,
        danger: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let hover = self.hover_value(key);
        let bg = if active {
            p.accent_soft
        } else if danger && hover > 0.01 {
            alpha_mul(p.danger, 0.10 * hover)
        } else {
            alpha_mul(p.hover, hover)
        };
        let fg = if active {
            p.accent
        } else if danger && hover > 0.5 {
            p.danger
        } else {
            p.text_secondary
        };
        div()
            .id(key)
            .w(px(28.))
            .h(px(28.))
            .rounded(px(7.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(bg)
            .child(icon_el(icon, 14., fg))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                cx.notify();
            }))
    }

    fn detail_text_button(
        &self,
        key: &'static str,
        label: &'static str,
        active: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let hover = self.hover_value(key);
        div()
            .id(key)
            .h(px(24.))
            .px(px(7.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_size(px(11.5))
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::NORMAL
            })
            .text_color(if active { p.text } else { p.text_secondary })
            .bg(if active {
                p.raised
            } else {
                alpha_mul(p.hover, hover)
            })
            .child(label)
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                cx.notify();
            }))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        detail_toolbar_pads, filmstrip_window, space_press_action, space_release_action, SpacePress,
        SpaceRelease,
    };
    use crate::PreviewMode;
    use std::time::{Duration, Instant};

    #[test]
    fn space_press_prioritizes_selection_then_hover() {
        assert_eq!(
            space_press_action(None, Some(3), Some(1), 8, false, false, false),
            SpacePress::Open(3)
        );
        assert_eq!(
            space_press_action(None, None, Some(2), 8, false, false, false),
            SpacePress::Open(2)
        );
        assert_eq!(
            space_press_action(None, None, None, 8, false, false, false),
            SpacePress::Ignore
        );
        assert_eq!(
            space_press_action(Some(PreviewMode::QuickLook), Some(3), Some(1), 8, false, false, false),
            SpacePress::CloseQuickLook
        );
        assert_eq!(
            space_press_action(Some(PreviewMode::Detail), Some(3), Some(1), 8, false, false, false),
            SpacePress::Ignore
        );
        assert_eq!(
            space_press_action(Some(PreviewMode::StandaloneVideo), Some(3), Some(1), 8, false, false, false),
            SpacePress::Ignore
        );
        assert_eq!(
            space_press_action(None, Some(9), Some(1), 8, false, false, false),
            SpacePress::Open(1)
        );
        // 长按连发 / 按住期间不能把刚打开的快看关掉。
        assert_eq!(
            space_press_action(Some(PreviewMode::QuickLook), Some(3), Some(1), 8, true, true, false),
            SpacePress::Ignore
        );
        assert_eq!(
            space_press_action(Some(PreviewMode::Detail), Some(3), Some(1), 8, false, true, true),
            SpacePress::Ignore
        );
        // 视频项空格是播放/暂停，不关闭快看、不切图。
        assert_eq!(
            space_press_action(Some(PreviewMode::QuickLook), Some(3), Some(1), 8, false, false, true),
            SpacePress::ToggleVideo
        );
        assert_eq!(
            space_press_action(Some(PreviewMode::Detail), Some(3), Some(1), 8, false, false, true),
            SpacePress::ToggleVideo
        );
    }

    #[test]
    fn space_release_short_keeps_and_long_closes() {
        let now = Instant::now();
        assert_eq!(space_release_action(None, now), SpaceRelease::Ignore);
        assert_eq!(
            space_release_action(Some(now - Duration::from_millis(120)), now),
            SpaceRelease::Keep
        );
        assert_eq!(
            space_release_action(Some(now - Duration::from_millis(300)), now),
            SpaceRelease::Close
        );
        assert_eq!(
            space_release_action(Some(now - Duration::from_millis(800)), now),
            SpaceRelease::Close
        );
    }

    #[test]
    fn detail_toolbar_avoids_window_controls() {
        // Windows：检查器收起时右侧必须让出 124px 窗口控制区；展开后内容已避开。
        assert_eq!(detail_toolbar_pads(false, 0.0, false), (14.0, 124.0));
        assert_eq!(detail_toolbar_pads(false, 224.0, true), (14.0, 14.0));
        // macOS：侧栏收起时红绿灯侵入左侧，安全区为 84px；展开后至少 14px。
        assert_eq!(detail_toolbar_pads(true, 0.0, true), (84.0, 14.0));
        assert_eq!(detail_toolbar_pads(true, 224.0, true), (14.0, 14.0));
    }

    #[test]
    fn filmstrip_window_boundaries() {
        assert_eq!(filmstrip_window(0, 0, 24), 0..0);
        assert_eq!(filmstrip_window(1, 0, 24), 0..1);
        assert_eq!(filmstrip_window(5, 2, 24), 0..5);
        assert_eq!(filmstrip_window(100, 0, 24), 0..49);
        assert_eq!(filmstrip_window(100, 50, 24), 26..75);
        assert_eq!(filmstrip_window(100, 99, 24), 51..100);
        assert_eq!(filmstrip_window(10, 10, 24), 0..0);
    }
}
