//! 图库第 2 层：内嵌详情工作区（沉浸画布 + 右上悬浮关闭/更多 + 底部胶片条）。
//!
//! 只替换图库中间内容区，左侧栏与右侧检查器保持现有实现不变；所有颜色取自
//! `palette.rs`。

use std::path::PathBuf;
use crate::palette::{alpha_mul, hex_to_hsla, inner_border_radius, mix};
use crate::ui::widgets::{TipPlacement, icon_el, pill_shadow, popup_shadow, with_icon_tip};
use crate::{AppView, ContextMenu, ContextMenuKind, PreviewAssetState, PreviewMode, PreviewReveal, PreviewSource};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use std::ops::Range;
use web_time::Instant;

/// 胶片条左右各保留的缩略图数量（当前项 + 前后各 24 = 最多 49 个）。
pub(crate) const FILMSTRIP_RADIUS: usize = 24;

mod logic;
mod icloud_header;
mod icloud_header_menu;
pub(crate) use logic::*;

impl AppView {
    /// QuickLook/Detail 共用的原图内容：就绪图、加载提示、真实丢失兜底、示范色卡。
    pub(crate) fn preview_asset_card(
        &self,
        state: PreviewAssetState,
        radius: f32,
        reveal: Option<PreviewReveal>,
        slot_tag: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = self.palette;
        match state {
            PreviewAssetState::Ready { path, underlay } => {
                let mut card = div().relative().size_full();
                // 底垫规划与 preview_asset_card 共用：动图主图/真主图就绪/透明格式一律不挂底垫；
                // 仅不透明静态图复用主池热图 Arc，只读查 reader 池，不在 reader 池冷解码底垫。
                let animated_player = crate::animated_images::is_decodable_animated_path(&path);
                let underlay_plan = {
                    let reader = self.library.reader_image_cache.read(cx);
                    let main_cache = self.library.image_cache.read(cx);
                    crate::preview_card_underlay_plan(
                        &path,
                        underlay.as_deref(),
                        animated_player,
                        &reader,
                        &main_cache,
                    )
                };
                if let crate::PreviewUnderlayPlan::MainPool(image) = underlay_plan {
                    card = card.child(
                        img(image)
                            .absolute()
                            .inset_0()
                            .size_full()
                            .rounded(px(radius))
                            .object_fit(ObjectFit::Contain),
                    );
                }
                let animated_fallback = if animated_player { None } else { underlay.clone() };
                let animated = crate::ui::animated_image::animated_or_none(
                    window,
                    cx,
                    &format!("{slot_tag}:{}", path.display()),
                    Some(path.clone()),
                    animated_fallback,
                    ObjectFit::Contain,
                    radius,
                    true,
                );
                match animated {
                    Some(element) => card.child(
                        div()
                            .absolute()
                            .inset_0()
                            .size_full()
                            .child(element),
                    ),
                    None => {
                        let fallback_required =
                            crate::animated_images::needs_static_fallback(&path);
                        let static_path = if fallback_required {
                            underlay.clone()
                        } else {
                            Some(path.clone())
                        };
                        if let Some(static_path) = static_path {
                            card.child(
                                crate::ui::widgets::asset_img(static_path)
                                    .absolute()
                                    .inset_0()
                                    .size_full()
                                    .rounded(px(radius))
                                    .object_fit(ObjectFit::Contain)
                                    .image_cache(&self.library.reader_image_cache),
                            )
                        } else {
                            // 无安全静态首帧时留空，绝不把动图/未知容器原件直连 `img()`。
                            card.child(div().absolute().inset_0().size_full())
                        }
                    }
                }
            }
            PreviewAssetState::Underlay(path) => {
                let main_cache = self.library.image_cache.clone();
                let ready = main_cache.read(cx).ready_image(&path);
                let layer: AnyElement = match ready {
                    Some(image) => img(image)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .rounded(px(radius))
                        .object_fit(ObjectFit::Contain)
                        .into_any_element(),
                    None => crate::ui::widgets::asset_img(path.as_path())
                        .absolute()
                        .inset_0()
                        .size_full()
                        .rounded(px(radius))
                        .object_fit(ObjectFit::Contain)
                        .image_cache(&main_cache)
                        .into_any_element(),
                };
                div().relative().size_full().child(layer)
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
                let action = reveal.map(|target| {
                    div()
                        .id("preview:locate")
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
                        }))
                        .into_any_element()
                });
                div().size_full().relative().child(
                    crate::ui::empty_state::empty_page_state(
                        &p,
                        0.0,
                        crate::ui::empty_state::empty_page_glyph(
                            IconName::TriangleAlert,
                            true,
                            &p,
                        ),
                        crate::i18n::t("原图文件丢失").to_string(),
                        reason,
                        p.text_secondary,
                        action,
                    ),
                )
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
        let total = self.preview_len();
        if total == 0 {
            self.modal.overlay = None;
            self.unpin_preview_visible(cx);
            return div();
        }
        let index = index.min(total - 1);
        if let Some(ov) = &mut self.modal.overlay {
            ov.index = index;
        }
        let now = Instant::now();
        let rm = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
        let Some(fx) = self.preview_image_fx(true, rm, now) else {
            return div();
        };
        let (c0, c1) = self.preview_placeholder_colors(index);
        let reveal = self.preview_reveal_target(index);

        let detail_h = self.viewport_h.max(300.0);
        // iCloud 照片（Apple 静态图片）使用已拍板的看图顶栏；其余来源沿用统一沉浸详情。
        let icloud_header = self.icloud_detail_header_applies(index);
        let header_h = if icloud_header { ICLOUD_DETAIL_BAR_H } else { 0.0 };
        let canvas_h = (detail_h - header_h - 76.0).max(120.0);
        let header = icloud_header.then(|| self.render_icloud_detail_header(index, total, window, cx));

        let stage_bg = if p.is_dark {
            mix(p.canvas, p.raised, 0.55)
        } else {
            p.canvas
        };
        let is_video = self.preview_media_is_video(index);
        let canvas = if is_video {
            let center_x = self.chrome.sidebar_spring.value.max(0.0)
                + self.collection.content_w * 0.5;
            let stage_avail_w = self.media_notes_video_avail_w(
                center_x,
                (self.collection.content_w - 96.0).max(160.0),
            );
            div()
                .id("detail:video-canvas")
                .relative()
                .h(px(canvas_h))
                .min_h(px(0.))
                .w_full()
                .bg(stage_bg)
                .child(self.render_preview_video_stage(
                    index,
                    stage_avail_w,
                    (canvas_h - 24.0).max(120.0),
                    52.0,
                    window,
                    cx,
                ))
        } else {
            let asset = self.preview_asset_state(index, cx);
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
                image_radius: crate::ui::overlay::DETAIL_IMAGE_RADIUS,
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
                .render_image_viewer_canvas(viewer, window, cx)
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
                        .image_cache(&self.library.reader_image_cache)
                        .opacity(prev_a),
                );
            }
            c = c.child(inner);
            if let (Some(rect), Some(fly_asset)) = (fly_rect, fly_asset) {
                // 画面舞台紧随顶栏：iCloud 顶栏 52px，其余来源无顶栏从 0 起算。
                let origin = (self.chrome.sidebar_spring.value.max(0.0), header_h);
                c = c.child(self.render_preview_fly_layer(
                    fly_asset,
                    rect,
                    fly_opacity,
                    origin,
                    6.0,
                    Some(p.card_border),
                    true,
                    window,
                    cx,
                ));
            }
            if let Some(notice) = self.preview_apple_image_notice_overlay(index, cx) {
                c = c.child(notice);
            }
            if let Some(live_stage) = self.render_apple_live_stage(
                index,
                crate::ui::overlay::live_photo::AppleLiveSurface::Detail,
                cx,
            ) {
                c = c.child(live_stage);
            }
            c
        };

        let can_prev = self.preview_neighbor_index(-1).is_some();
        let can_next = self.preview_neighbor_index(1).is_some();
        let prev_btn = self
            .detail_arrow_button("detail:prev", IconName::ChevronLeft, can_prev, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if this.preview_neighbor_index(-1).is_some() {
                    this.preview_step(-1, cx);
                }
                cx.notify();
            }));
        let next_btn = self
            .detail_arrow_button("detail:next", IconName::ChevronRight, can_next, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if this.preview_neighbor_index(1).is_some() {
                    this.preview_step(1, cx);
                }
                cx.notify();
            }));

        // 保留基线白色独立胶片条：56px 方形缩略图、选中蓝边、滚动切片；箭头移到左右两侧。
        let visible = (((self.collection.content_w - 96.0) / 64.0).floor() as usize).max(1);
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
            .px(px(46.))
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
                    if this.preview_neighbor_index(step).is_some() {
                        this.preview_step(step, cx);
                    }
                    cx.notify();
                }
            }));
        for (ix, thumb, cell_bg) in strip_items {
            let selected = ix == index;
            let transparent_thumb =
                crate::transparency::thumb_shows_transparent_surface(thumb.as_deref());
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
                .when(transparent_thumb, |d| {
                    d.bg(crate::palette::thumb_grid_surface(p.is_dark))
                })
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
        let strip_row = div()
            .relative()
            .flex_shrink_0()
            .w_full()
            .h(px(76.))
            .child(strip)
            .child(
                div()
                    .absolute()
                    .left(px(10.))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .child(prev_btn),
            )
            .child(
                div()
                    .absolute()
                    .right(px(10.))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .child(next_btn),
            );

        if icloud_header {
            let dismiss = self.render_icloud_header_dismiss_layer(cx);
            return v_flex()
                .relative()
                .flex_1()
                .min_w(px(0.))
                .h(px(detail_h))
                .bg(p.canvas)
                .children(header)
                .child(canvas)
                .child(strip_row)
                .children(dismiss);
        }

        let caps = crate::platform::caps();
        let inspector_open = !self.chrome.inspector_state.collapsed();
        let (left_pad, right_pad) = detail_toolbar_pads(
            caps.is_macos,
            caps.window_controls_on_right,
            self.chrome.sidebar_spring.value.max(0.0),
            inspector_open,
        );
        let more_btn = self
            .detail_circle_button("detail:more", IconName::Ellipsis, None, cx)
            .relative()
            .child(crate::ui::shared::tile_rects::tile_rect_probe(&self.navigation.tile_rects, "detail:more".into()))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                let Some(rect) = this.navigation.tile_rects.get_visible("detail:more", this.viewport_w, this.viewport_h) else { return };
                this.show_context_menu(ContextMenu {
                    kind: ContextMenuKind::DetailMore,
                    pos: point(px(rect.x + rect.w), px(rect.y + rect.h)),
                });
                cx.notify();
            }));
        let close_btn = self
            .detail_circle_button("detail:close", IconName::X, None, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.close_preview();
                this.grid_focus.focus(window, cx);
                cx.notify();
            }));
        let mut floating_controls = h_flex()
            .absolute()
            .top(px(12.))
            .right(px(right_pad))
            .left(px(left_pad))
            .child(div().min_w(px(0.)).flex_1().overflow_hidden().whitespace_nowrap().text_ellipsis()
                .text_size(px(crate::ui::metrics::TEXT_BODY)).text_color(p.text).child(self.preview_title(index)))
            .child(div().flex_shrink_0().text_size(px(crate::ui::metrics::TEXT_CAPTION))
                .text_color(p.text_secondary).child(format!("{} / {}", index + 1, total)))
            .gap(px(8.))
            .items_center()
            .occlude();
        if let Some(live_btn) = self.render_apple_live_toolbar_button(index, cx) {
            floating_controls = floating_controls.child(live_btn);
        }
        let ai_shortcut = crate::ui::shortcuts::command_combo_label("item.copy_ai");
        let ai_btn = self
            .detail_circle_button(
                "detail:copy-agent",
                IconName::Sparkles,
                Some((crate::i18n::t("复制给 Agent"), ai_shortcut)),
                cx,
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.copy_ai_detail_preview(cx);
            }));
        let mut floating_controls = floating_controls.child(ai_btn).child(more_btn);
        if self.collection.content_w >= crate::ui::overlay::DETAIL_INSPECTOR_MIN_W {
            floating_controls = floating_controls.child(self.detail_circle_button("detail:inspector",
                if inspector_open { IconName::PanelRight } else { IconName::PanelRightClose }, None, cx)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.toggle_inspector();
                    cx.notify();
                })));
        }
        let floating_controls = floating_controls.child(close_btn);
        let zoom = (!is_video).then(|| h_flex().absolute().left_0().right_0()
            .bottom(px(detail_h - canvas_h + crate::ui::overlay::QUICKLOOK_IMAGE_CTRL_BOTTOM))
            .justify_center().child(self.image_zoom_controls(index, total, false, cx)));

        v_flex()
            .relative()
            .flex_1()
            .min_w(px(0.))
            .h(px(detail_h))
            .bg(p.canvas)
            .child(canvas)
            .child(strip_row)
            .children(zoom)
            .child(floating_controls)
    }

    fn detail_arrow_button(
        &self,
        key: &'static str,
        icon: IconName,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let hover = if enabled { self.hover_value(key) } else { 0.0 };
        div()
            .id(key)
            .w(px(30.))
            .h(px(30.))
            .rounded_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .when(enabled, |d| d.cursor_pointer())
            .bg(if enabled {
                alpha_mul(p.hover, hover)
            } else {
                crate::palette::transparent()
            })
            .border_1()
            .border_color(if enabled {
                alpha_mul(p.border, 0.85)
            } else {
                alpha_mul(p.border, 0.35)
            })
            .opacity(if enabled { 1.0 } else { 0.36 })
            .child(icon_el(
                icon,
                15.,
                if enabled {
                    mix(p.text_secondary, p.text, hover)
                } else {
                    p.text_tertiary
                },
            ))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                cx.notify();
            }))
    }

    /// 详情圆形按钮：可附带共享悬停提示（label + 平台化快捷键）。
    fn detail_circle_button(
        &self,
        key: &'static str,
        icon: IconName,
        tip: Option<(&'static str, String)>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let hover = self.hover_value(key);
        let tip_label = tip.as_ref().map(|(label, _)| *label);
        let tip_shortcut = tip.as_ref().map(|(_, shortcut)| shortcut.clone());
        let btn = div()
            .id(key)
            .relative()
            .w(px(34.))
            .h(px(34.))
            .rounded_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(mix(p.raised, p.hover, hover * 0.35))
            .border_1()
            .border_color(if hover > 0.5 { p.border } else { alpha_mul(p.border, 0.72) })
            .shadow(pill_shadow(p.is_dark))
            .focusable()
            .tab_index(0)
            .focus_visible(move |s| s.bg(p.accent_soft))
            .child(icon_el(icon, 15., mix(p.text_secondary, p.text, hover)))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                if tip_label.is_some() {
                    if *h {
                        this.tip_enter("detail", key);
                    } else {
                        this.tip_leave("detail", key);
                    }
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                    if tip_label.is_some() {
                        this.tip_press("detail", key);
                    }
                    cx.notify();
                }),
            );
        match tip_label {
            Some(label) => with_icon_tip(
                btn,
                &p,
                self.active_tip(),
                key,
                TipPlacement::BelowRight,
                label,
                tip_shortcut.as_deref(),
            ),
            None => btn,
        }
    }

}

#[cfg(test)]
#[path = "../../tests/unit/ui_detail_view_tests.rs"]
mod tests;
