//! 图库第 2 层：内嵌详情工作区（顶部工具栏 + 中央画布 + 底部胶片条）。
//!
//! 只替换图库中间内容区，左侧栏与右侧检查器保持现有实现不变；所有颜色取自
//! `palette.rs`。

use std::path::PathBuf;
use crate::palette::{alpha_mul, hex_to_hsla, inner_border_radius, mix};
use crate::ui::widgets::{icon_el, popup_shadow};
use crate::{AppView, PreviewAssetState, PreviewMode, PreviewReveal, PreviewSource};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::ops::Range;
use web_time::Instant;

/// 胶片条左右各保留的缩略图数量（当前项 + 前后各 24 = 最多 49 个）。
pub(crate) const FILMSTRIP_RADIUS: usize = 24;

mod logic;
pub(crate) use logic::*;

impl AppView {
    /// QuickLook/Detail 共用的原图内容：就绪图、加载提示、真实丢失兜底、示范色卡。
    pub(crate) fn preview_asset_card(
        &self,
        state: PreviewAssetState,
        radius: f32,
        reveal: Option<PreviewReveal>,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        match state {
            PreviewAssetState::Ready { path, underlay } => {
                let mut card = div().relative().size_full();
                // 原图纹理解码出第一帧前，先放大显示 512 缩略图占位；
                // 原图就绪后盖住它，点开大图立即有画面，随后变清晰。
                if let Some(underlay) = underlay {
                    card = card.child(
                        crate::ui::widgets::asset_img(underlay)
                            .absolute()
                            .inset_0()
                            .size_full()
                            .rounded(px(radius))
                            .object_fit(ObjectFit::Contain)
                            .image_cache(&self.library.image_cache),
                    );
                }
                card.child(
                    crate::ui::widgets::asset_img(path)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .rounded(px(radius))
                        .object_fit(ObjectFit::Contain)
                        .image_cache(&self.library.image_cache),
                )
            }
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
                let mut card = v_flex()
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
                    );
                if let Some(target) = reveal {
                    card = card.child(
                        div()
                            .id("preview:locate")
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
                                this.reveal_preview_target(target.clone());
                            })),
                    );
                }
                card.into()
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
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        let source = self.preview_source();
        let Some((index, zoom, pan, actual)) = self
            .modal.overlay
            .as_ref()
            .filter(|ov| ov.mode == PreviewMode::Detail)
            .map(|ov| (ov.index, ov.zoom, ov.pan, ov.actual))
        else {
            return div();
        };
        let total = self.preview_len();
        if total == 0 {
            self.modal.overlay = None;
            return div();
        }
        let index = index.min(total - 1);
        if let Some(ov) = &mut self.modal.overlay {
            ov.index = index;
        }
        let title = self.preview_title(index);
        let (img_w, img_h) = self.preview_dims(index);
        let (c0, c1) = self.preview_placeholder_colors(index);
        let reveal = self.preview_reveal_target(index);
        let item_id = if source == PreviewSource::Gallery {
            self.collection.items.get(index).map(|item| item.id.clone())
        } else {
            None
        };
        let counter = format!("{} / {}", index + 1, total);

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
                if let Some(ov) = &mut this.modal.overlay {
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
                if let Some(ov) = &mut this.modal.overlay {
                    ov.actual = true;
                    ov.zoom = 1.0;
                    ov.pan = point(px(0.), px(0.));
                }
                cx.notify();
            }));
        // 主图库专有动作（复制/删除）只在图库来源出现；Quiet 是只读源。
        let mut file_tools = h_flex().h(px(30.)).gap(px(2.)).items_center();
        if let Some(id) = item_id.clone() {
            let copy_id = id.clone();
            let copy_btn = self
                .detail_icon_button("detail:copy", IconName::Copy, false, false, cx)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                    this.bg.send(crate::bg::Job::CopyItems(vec![copy_id.clone()]));
                }));
            let delete_btn = self
                .detail_icon_button("detail:delete", IconName::Trash, false, true, cx)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    // 与 GPUI Delete 快捷键共用同一条删除/顺延路径。
                    this.delete_current_preview_item(cx);
                }));
            let reveal_id = id.clone();
            let reveal_btn = self
                .detail_icon_button("detail:reveal", IconName::FolderOpen, false, false, cx)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                    this.bg
                        .send(crate::bg::Job::RevealInFinder(reveal_id.clone()));
                }));
            file_tools = file_tools.child(copy_btn).child(reveal_btn).child(delete_btn);
        } else if let Some(target) = reveal.clone() {
            let reveal_btn = self
                .detail_icon_button("detail:reveal", IconName::FolderOpen, false, false, cx)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                    this.reveal_preview_target(target.clone());
                }));
            file_tools = file_tools.child(reveal_btn);
        }

        let detail_h = self.viewport_h.max(300.0);
        let canvas_h = (detail_h - 52.0 - 76.0).max(120.0);
        let canvas_w = (self.collection.content_w - 1.0).max(240.0);
        let max_w = (canvas_w - 112.0).max(120.0);
        let max_h = (canvas_h - 72.0).max(100.0);
        let fit = (max_w / img_w).min(max_h / img_h).max(0.001);
        let zoom_text = zoom_label(actual, zoom, fit);
        let zoom_out = self
            .detail_icon_button("detail:zoom-out", IconName::ZoomOut, false, false, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(ov) = &mut this.modal.overlay {
                    // 保持当前适应/1:1 模式，只改倍率，避免从 1:1 跳回适应。
                    ov.zoom = (ov.zoom * 0.9).clamp(0.25, 4.0);
                }
                cx.notify();
            }));
        let zoom_pill = div()
            .id("detail:zoom-pill")
            .h(px(28.))
            .px(px(6.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .cursor_pointer()
            .text_size(px(11.5))
            .text_color(p.text_secondary)
            .child(zoom_text)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(ov) = &mut this.modal.overlay {
                    ov.actual = false;
                    ov.zoom = 1.0;
                    ov.pan = point(px(0.), px(0.));
                }
                cx.notify();
            }));
        let zoom_in = self
            .detail_icon_button("detail:zoom-in", IconName::ZoomIn, false, false, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if let Some(ov) = &mut this.modal.overlay {
                    ov.zoom = (ov.zoom * 1.1).clamp(0.25, 4.0);
                }
                cx.notify();
            }));

        let inspector_open = !self.chrome.inspector_state.collapsed();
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

        // 顶栏工具统一为同一种裸按钮 + 悬停底色，分组之间只用 1px 细线分隔；
        // 不再把中间一组包进灰色药丸、右侧缩放与检查器裸放。
        let mut center_tools = h_flex().h(px(30.)).gap(px(2.)).items_center();
        center_tools = center_tools
            .child(fit_btn)
            .child(actual_btn)
            .child(div().w(px(1.)).h(px(14.)).mx(px(2.)).bg(p.divider));
        center_tools = center_tools.child(file_tools);

        let (left_pad, right_pad) = detail_toolbar_pads(
            crate::platform::caps().is_macos,
            self.chrome.sidebar_spring.value.max(0.0),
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
                    .child(zoom_out)
                    .child(zoom_pill)
                    .child(zoom_in)
                    .child(div().w(px(1.)).h(px(16.)).mx(px(2.)).bg(p.divider))
                    .child(inspector_btn),
            );

        let stage_bg = if p.is_dark {
            mix(p.canvas, p.raised, 0.55)
        } else {
            p.canvas
        };
        // 只有放大到超过画布才允许拖拽。
        let can_pan = {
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
                if let Some(ov) = &mut this.modal.overlay {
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
                    if !can_pan {
                        return;
                    }
                    if let Some(ov) = &mut this.modal.overlay {
                        ov.drag = Some(ev.position);
                        ov.dragged = false;
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                if !can_pan {
                    return;
                }
                if let Some(ov) = &mut this.modal.overlay {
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
                    if let Some(ov) = &mut this.modal.overlay {
                        ov.drag = None;
                    }
                    cx.notify();
                }),
            );

        let scale = if actual { zoom } else { fit * zoom };
        let block_w = (img_w * scale).max(40.0);
        let block_h = (img_h * scale).max(40.0);
        let asset = self.preview_asset_state(index);
        // 真实图片自己铺满整块；只有加载/缺失/示范态才需要占位底色，
        // 否则外层直角底色会从图片圆角外缘透出来。
        let image_bg = if matches!(&asset, PreviewAssetState::Ready { .. }) {
            crate::palette::transparent()
        } else {
            mix(c0, c1, 0.25)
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
                    if let Some(ov) = &mut this.modal.overlay {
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
            asset,
            inner_border_radius(6.0, 1.0),
            reveal.clone(),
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
        let visible = ((self.collection.content_w / 64.0).floor() as usize).max(1);
        let radius = ((visible.saturating_sub(1) / 2).max(2)).min(FILMSTRIP_RADIUS);
        let range = filmstrip_window(total, index, radius);
        let strip_items: Vec<(usize, Option<PathBuf>, Hsla)> = match source {
            PreviewSource::Gallery => range
                .clone()
                .filter_map(|ix| {
                    self.collection.items.get(ix).cloned().map(|item| {
                        let thumb = self.thumb_for(&item.id, 128);
                        let bg = item
                            .palette
                            .first()
                            .map(|color| hex_to_hsla(color))
                            .unwrap_or(p.subtle);
                        (ix, thumb, bg)
                    })
                })
                .collect(),
            PreviewSource::Quiet => range
                .clone()
                .filter_map(|ix| {
                    let image = self.quiet.flat.get(ix)?.clone();
                    let root = self.quiet.root.clone()?;
                    let thumb = self.quiet.thumbs.thumb(&image, ix, &root, &self.bg, 128);
                    Some((ix, thumb, p.subtle))
                })
                .collect(),
        };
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
        for (ix, thumb, cell_bg) in strip_items {
            let selected = ix == index;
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
                    crate::ui::widgets::asset_img(path.as_path())
                        .size_full()
                        .rounded(px(inner_border_radius(7.0, 2.0)))
                        .object_fit(ObjectFit::Cover)
                        .image_cache(&self.library.image_cache),
                );
            }
            strip = strip.child(cell.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if this.preview_source() == PreviewSource::Quiet {
                    this.open_quiet_detail(ix, cx);
                } else {
                    this.open_detail(ix, cx);
                }
            })));
        }

        v_flex()
            .relative()
            .flex_1()
            .min_w(px(0.))
            .h(px(detail_h))
            .bg(p.canvas)
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| {
                if let Some(ov) = &mut this.modal.overlay {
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
            .h(px(28.))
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
            // 激活态与图标钮、标签胶囊同一套：accent_soft 浅底 + accent 文字。
            .text_color(if active { p.accent } else { p.text_secondary })
            .bg(if active {
                p.accent_soft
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
#[path = "../../tests/unit/ui_detail_view_tests.rs"]
mod tests;
