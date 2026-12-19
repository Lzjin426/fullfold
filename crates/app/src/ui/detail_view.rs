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
/// 顶栏文件操作区固定宽度：4 个 28px 图标钮 + 2px 间距 ×3。
/// 预留固定槽位后，主图库（复制/对照窗/定位/删除）切到外部仓库（对照窗/定位）时中间按钮组不横向挪位。
pub(crate) const DETAIL_FILE_TOOLS_W: f32 = 118.0;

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
                // 仅 JPEG/BMP 等不透明格式在解码前保留 512 缩略图底垫；
                // PNG/WebP 等透明图不再常驻底垫，避免原图就绪后透出模糊底（P2-1）。
                if let Some(underlay) = crate::underlay_visible(&path, underlay) {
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
                        .child(crate::i18n::t("正在加载原图…")),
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
                            .child(crate::i18n::t("原图文件丢失")),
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
                            .child(crate::i18n::t("定位文件"))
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
                                .child(crate::i18n::t("示范图库素材")),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .text_color(p.text_tertiary)
                                .child(crate::i18n::t("无本地原图，仅用于界面演示")),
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
        let source = self.preview_source();
        let Some(index) = self
            .modal
            .overlay
            .as_ref()
            .filter(|ov| ov.mode == PreviewMode::Detail)
            .map(|ov| ov.index)
        else {
            return div();
        };
        let actual = self.overlay_is_actual();
        let total = self.preview_len();
        if total == 0 {
            self.modal.overlay = None;
            return div();
        }
        let index = index.min(total - 1);
        if let Some(ov) = &mut self.modal.overlay {
            ov.index = index;
        }
        let now = Instant::now();
        let rm = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
        // 详情与快看共用同一动效原语：卡片/工具栏/胶片条固定，只动图片本体。
        let Some(fx) = self.preview_image_fx(true, rm, now) else {
            return div();
        };
        let title = self.preview_title(index);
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
            .detail_text_button("detail:fit", crate::i18n::t("适应"), !actual, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.overlay_reset_fit();
                cx.notify();
            }));
        let actual_btn = self
            .detail_text_button("detail:actual", "1:1", actual, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                // 1:1 是幂等动作，重复点击不会切回「适应」。
                this.overlay_set_actual();
                cx.notify();
            }));
        // 主图库专有动作（复制/删除）只在图库来源出现；Quiet 是只读源。
        // 固定宽度占位，避免文件操作按钮增减导致中间按钮组整体横向漂移。
        let mut file_tools = h_flex()
            .h(px(30.))
            .w(px(DETAIL_FILE_TOOLS_W))
            .gap(px(2.))
            .items_center();
        let compare_source = source;
        let compare_index = index;
        let compare_btn = self
            .detail_icon_button("detail:compare", IconName::AppWindow, false, false, cx)
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                let anchor = crate::ui::compare_window::window_center_global(window);
                this.open_compare_window_for_preview_source(
                    compare_source,
                    compare_index,
                    Some(anchor),
                    cx,
                );
            }));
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
            file_tools = file_tools
                .child(copy_btn)
                .child(compare_btn)
                .child(reveal_btn)
                .child(delete_btn);
        } else {
            file_tools = file_tools.child(compare_btn);
            if let Some(target) = reveal.clone() {
                let reveal_btn = self
                    .detail_icon_button("detail:reveal", IconName::FolderOpen, false, false, cx)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, _| {
                        this.reveal_preview_target(target.clone());
                    }));
                file_tools = file_tools.child(reveal_btn);
            }
        }

        let detail_h = self.viewport_h.max(300.0);
        let canvas_h = (detail_h - 52.0 - 76.0).max(120.0);
        let zoom_text = self.overlay_zoom_text();
        let zoom_out = self
            .detail_icon_button("detail:zoom-out", IconName::ZoomOut, false, false, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                // 保持当前适应/1:1 模式，只改倍率，避免从 1:1 跳回适应。
                this.overlay_zoom_step(false);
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
                this.overlay_reset_fit();
                cx.notify();
            }));
        let zoom_in = self
            .detail_icon_button("detail:zoom-in", IconName::ZoomIn, false, false, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.overlay_zoom_step(true);
                cx.notify();
            }));

        let media_notes_entry = self.render_media_notes_entry_button(
            "detail:media-notes",
            crate::ui::tooltip::TipPlacement::BelowRight,
            cx,
        );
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

        let caps = crate::platform::caps();
        let (left_pad, right_pad) = detail_toolbar_pads(
            caps.is_macos,
            caps.window_controls_on_right,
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
                    .children(media_notes_entry)
                    .child(div().w(px(1.)).h(px(16.)).mx(px(2.)).bg(p.divider))
                    .child(inspector_btn),
            );

        let stage_bg = if p.is_dark {
            mix(p.canvas, p.raised, 0.55)
        } else {
            p.canvas
        };
        let is_video = self.preview_media_is_video(index);
        let mut canvas = if is_video {
            div()
                .id("detail:video-canvas")
                .relative()
                .h(px(canvas_h))
                .min_h(px(0.))
                .w_full()
                .bg(stage_bg)
                .child(self.render_preview_video_stage(
                    index,
                    (self.collection.content_w - 96.0).max(160.0),
                    (canvas_h - 24.0).max(120.0),
                    window,
                    cx,
                ))
        } else {
            let asset = self.preview_asset_state(index);
            self.hold_preview_asset(&asset, cx);
            self.hold_preview_prev_texture(fx.prev_texture.as_deref(), cx);
            let reveal_card = reveal.clone();
            let prev_fade = fx.prev_fade.clone();
            let has_prev_fade = prev_fade.is_some();
            let fly_rect = if fx.fly_active {
                self.preview_shown_image_rect().and_then(|shown| {
                    crate::ui::preview_fx::preview_fly_rect(fx.fly_source, shown, fx.progress)
                })
            } else {
                None
            };
            let fly_active = fly_rect.is_some();
            let fly_opacity = if fly_active {
                crate::ui::preview_fx::preview_fly_opacity(true, fx.progress)
            } else {
                1.0
            };
            let fly_asset = if fly_active { Some(asset.clone()) } else { None };
            let viewer = crate::ui::image_viewer::ImageViewerCanvas {
                id: "detail:canvas",
                surface: crate::ui::image_viewer::ViewerSurface::Overlay,
                asset: crate::ui::image_viewer::ViewerAsset::Preview(asset),
                image_radius: 6.0,
                image_border: Some(p.card_border),
                image_shadow: true,
                reveal: reveal_card,
                placeholder_colors: (c0, c1),
                // 切图交叉淡化时画布透明，旧图才能从舞台底部透出；静止时仍由画布铺底。
                body_bg: if has_prev_fade { crate::palette::transparent() } else { stage_bg },
                media_notes: true,
                image_offset_x: fx.switch_x,
                image_opacity: if fly_active { 0.0 } else { fx.switch_alpha },
            };
            let inner = self
                .render_image_viewer_canvas(viewer, cx)
                .size_full();
            let mut c = div()
                .id("detail:stage")
                .relative()
                .h(px(canvas_h))
                .min_h(px(0.))
                .w_full()
                .overflow_hidden()
                .bg(stage_bg);
            if let Some((prev_path, prev_a)) = prev_fade {
                c = c.child(
                    crate::ui::widgets::asset_img(prev_path.as_path())
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Contain)
                        .image_cache(&self.library.image_cache)
                        .opacity(prev_a),
                );
            }
            c = c.child(inner);
            if let (Some(rect), Some(fly_asset)) = (fly_rect, fly_asset) {
                let origin = (self.chrome.sidebar_spring.value.max(0.0), 52.0);
                c = c.child(self.render_preview_fly_layer(
                    fly_asset,
                    rect,
                    fly_opacity,
                    origin,
                    6.0,
                    Some(p.card_border),
                    true,
                    cx,
                ));
            }
            if let Some(notice) = self.preview_apple_image_notice_overlay(index, cx) {
                c = c.child(notice);
            }
            c
        };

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
                    let root = self.quiet.item_root(ix)?;
                    let eagle = self.quiet_image_is_eagle(ix);
                    let thumb = self.quiet.thumbs.thumb(&image, ix, &root, &self.bg, 128, eagle);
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
                let step = if let Some(ov) = &mut this.modal.overlay {
                    filmstrip_scroll_step(ev, &mut ov.filmstrip, Instant::now())
                } else {
                    None
                };
                if let Some(step) = step {
                    this.preview_step(step, cx);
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
