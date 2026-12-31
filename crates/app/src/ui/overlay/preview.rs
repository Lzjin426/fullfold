//! Overlay preview.

use super::*;

impl AppView {
    // ---------- 高清空格大图预览 ----------

    /// 返回 `(base 部分, overlay 部分)`：快看视频打开且启用真分层时，遮罩/卡片底/
    /// 舞台与封面留在 base（原生视频表面下方），顶部/底部/翻页控件放 overlay（原生表面上方）；
    /// 其它情况整层作为 overlay 返回。
    pub(crate) fn render_overlay(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Option<AnyElement>, Option<AnyElement>) {
        if self.apple_display_unverified() {
            return (None, None);
        }
        let Some(mode) = self.modal.overlay.as_ref().map(|ov| ov.mode) else {
            return (None, None);
        };
        if mode == crate::PreviewMode::Detail {
            // 详情是内嵌工作区，由 content.rs 渲染，不是全窗浮层。
            return (None, None);
        }
        let now = Instant::now();
        let rm = (cx.reduce_motion() || !crate::motion::ui_motion_enabled());
        let Some(fx) = self.preview_image_fx(false, rm, now) else {
            return (None, None);
        };
        let total = self.preview_len();
        if total == 0 {
            return (None, None);
        }
        let index = fx.index.min(total - 1);
        if mode == crate::PreviewMode::QuickLook && !self.preview_media_is_video(index) {
            return (
                None,
                self.render_image_quicklook_overlay(index, total, &fx, window, cx)
                    .map(|d| d.into_any_element()),
            );
        }
        let prog = fx.progress;
        let p = self.palette;
        let title = self.preview_title(index);
        let counter = format!("{} / {}", index + 1, total);
        let (c0, c1) = self.preview_placeholder_colors(index);
        let reveal = self.preview_reveal_target(index);

        // 卡片始终固定在最终位置：动画只作用于图片层，控件/胶囊不缩放不位移。
        let (dst_x, dst_y, card_w, card_h) = quicklook_card_rect(self.viewport_w, self.viewport_h);
        let is_video = self.preview_media_is_video(index);
        let split = is_video && self.composition_enabled();
        let asset = if is_video {
            crate::PreviewAssetState::Placeholder
        } else {
            let asset = self.preview_asset_state(index, cx);
            self.hold_preview_asset(&asset, cx);
            asset
        };
        self.hold_preview_prev_texture(fx.prev_texture.as_deref(), cx);
        let shown_image = if is_video { None } else { self.preview_shown_image_rect() };
        let fly_rect = if fx.fly_active && !is_video {
            shown_image.and_then(|shown| {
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
        let (switch_x, switch_alpha, prev_fade) = (fx.switch_x, fx.switch_alpha, fx.prev_fade);
        let actual = self.overlay_is_actual();
        let zoom_text = self
            .viewer_viewport(crate::ui::image_viewer::ViewerSurface::Overlay)
            .map(|vp| {
                let s = self.viewer_scale(crate::ui::image_viewer::ViewerSurface::Overlay, &vp);
                format!("{}%", (s * 100.0).round().max(1.0) as u32)
            })
            .unwrap_or_else(|| "100%".to_string());
        let close_key = "ql:close";
        let expand_key = "ql:expand";
        let prev_key = "ql:prev";
        let next_key = "ql:next";
        let prev_hover = self.hover_value(prev_key);
        let next_hover = self.hover_value(next_key);

        let capsule_bg = crate::palette::with_alpha(0x1E1E20, 0.88);
        let capsule_border = hsla(0., 0., 1., 0.14);
        let capsule_sep = hsla(0., 0., 1., 0.16);
        let capsule_fg = hsla(0., 0., 0.95, 0.96);
        let capsule_muted = hsla(0., 0., 0.82, 0.84);
        let capsule_shadow = vec![BoxShadow {
            color: hsla(0., 0., 0., 0.34),
            offset: point(px(0.), px(6.)),
            blur_radius: px(20.),
            spread_radius: px(0.),
            inset: false,
        }];
        let top_btn = |key: &'static str, icon: IconName, hover: f32| {
            div()
                .id(key)
                .w(px(32.))
                .h(px(32.))
                .rounded(px(16.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(crate::palette::with_alpha(0x1E1E20, 0.72 + 0.18 * hover))
                .border_1()
                .border_color(hsla(0., 0., 1., 0.16 + 0.18 * hover))
                .shadow(capsule_shadow.clone())
                .child(icon_el(icon, 14.5, capsule_fg))
        };
        let expand_hover = self.hover_value(expand_key);
        let close_hover = self.hover_value(close_key);

        let body_bg = if p.is_dark {
            crate::palette::with_alpha(0x161618, 1.0)
        } else {
            p.canvas
        };
        let card_inner_r = inner_border_radius(RADIUS_DIALOG, 1.0);
        let mut body = if is_video {
            let body_h = (card_h - 68.0).max(120.0);
            // 视频舞台避开右上角浮动按钮带（52px）与打开的标注面板右栏。
            let center_x = dst_x + card_w * 0.5;
            let stage_avail_w = self.media_notes_video_avail_w(
                center_x,
                (card_w - 96.0).max(160.0),
            );
            div()
                .id("ql:video-body")
                .relative()
                .flex_1()
                .min_h(px(0.))
                .pb(px(52.))
                .bg(body_bg)
                .rounded(px(card_inner_r))
                .child(self.render_preview_video_stage(
                    index,
                    stage_avail_w,
                    body_h,
                    52.0,
                    window,
                    cx,
                ))
        } else {
            let has_prev_fade = prev_fade.is_some();
            let canvas_asset = asset.clone();
            let viewer = crate::ui::image_viewer::ImageViewerCanvas {
                id: "ql:canvas",
                surface: crate::ui::image_viewer::ViewerSurface::Overlay,
                asset: crate::ui::image_viewer::ViewerAsset::Preview(asset),
                image_radius: crate::ui::overlay::DETAIL_IMAGE_RADIUS,
                image_border: None,
                image_shadow: true,
                reveal: reveal.clone(),
                placeholder_colors: (c0, c1),
                // 切图交叉淡化时画布透明，旧图才能从底部透出；静止时仍由画布铺底。
                body_bg: if has_prev_fade { crate::palette::transparent() } else { body_bg },
                media_notes: true,
                image_offset_x: switch_x,
                image_opacity: if fly_active { 0.0 } else { switch_alpha },
            };
            let b = self
                .render_image_viewer_canvas(viewer, window, cx)
                .size_full()
                .rounded(px(card_inner_r));
            // 飞行层可越出固定卡片边界，层级在卡内导航/顶栏/底栏控件之下。
            let mut stage = div()
                .id("ql:stage")
                .relative()
                .flex_1()
                .min_h(px(0.))
                .rounded(px(card_inner_r))
                .bg(body_bg);
            if let Some((prev_path, prev_a)) = prev_fade {
                stage = stage.child(
                    crate::ui::widgets::asset_img(prev_path.as_path())
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Contain)
                        .rounded(px(card_inner_r))
                        .image_cache(&self.library.reader_image_cache)
                        .opacity(prev_a),
                );
            }
            stage = stage.child(b);
            if fly_active {
                if let Some(rect) = fly_rect {
                    stage = stage.child(self.render_preview_fly_layer(
                        canvas_asset,
                        rect,
                        fly_opacity,
                        (dst_x + 1.0, dst_y + 1.0),
                        6.0,
                        None,
                        true,
                        window,
                        cx,
                    ));
                }
            }
            if let Some(notice) = self.preview_apple_image_notice_overlay(index, cx) {
                stage = stage.child(notice);
            }
            stage
        };
        let nav_prev = (total > 1).then(|| {
            div()
                .absolute()
                .left(px(14.))
                .top(px(0.))
                .bottom(px(0.))
                .flex()
                .items_center()
                .child(
                    self.quicklook_nav_button(prev_key, IconName::ChevronLeft, prev_hover, cx)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.preview_step(-1, cx);
                        })),
                )
        });
        let nav_next = (total > 1).then(|| {
            div()
                .absolute()
                .right(px(14.))
                .top(px(0.))
                .bottom(px(0.))
                .flex()
                .items_center()
                .child(
                    self.quicklook_nav_button(next_key, IconName::ChevronRight, next_hover, cx)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.preview_step(1, cx);
                        })),
                )
        });
        // 顶部浮层：左上柔和标题胶囊 + 右上展开详情 / 关闭圆形按钮
        let controls_pad = crate::ui::overlay::window_controls_overlap_pad(
            self.viewport_w,
            dst_x + card_w,
        );
        let top_overlay = h_flex()
            .absolute()
            .top(px(12.))
            .left(px(14.))
            .right(px(14.))
            .pr(px(14.0 + controls_pad))
            .items_center()
            .justify_between()
            .gap(px(10.))
            .child(
                div()
                    .when(title.trim().is_empty(), |d| d.invisible())
                    .max_w(px((card_w * 0.56).max(120.0)))
                    .h(px(30.))
                    .px(px(11.))
                    .rounded(px(15.))
                    .bg(crate::palette::with_alpha(0x1E1E20, 0.72))
                    .border_1()
                    .border_color(hsla(0., 0., 1., 0.14))
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .min_w(px(0.))
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(capsule_fg)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(title),
                    ),
            )
            .child(
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .flex_shrink_0()
                    .when(!self.quicklook_video_uses_host_timeline(), |d| d.children(self.render_media_notes_entry_button(
                        "ql:media-notes",
                        crate::ui::tooltip::TipPlacement::BelowRight,
                        cx,
                    )))
                    .child(
                        top_btn(expand_key, IconName::Expand, expand_hover)
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(expand_key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                cx.stop_propagation();
                                if let Some(ix) = this.modal.overlay.as_ref().map(|ov| ov.index) {
                                    if this.preview_source() == PreviewSource::Quiet {
                                        this.open_quiet_detail(ix, cx);
                                    } else {
                                        this.open_detail(ix, cx);
                                    }
                                }
                            })),
                    )
                    .child(
                        top_btn(close_key, IconName::X, close_hover)
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                this.set_hover_target(close_key, if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                this.close_preview();
                                this.grid_focus.focus(window, cx);
                                cx.notify();
                            })),
                    ),
            );
        let top_overlay = Some(top_overlay);

        // 底部居中悬浮控制胶囊（计数 | 缩小 / 比例 / 放大 | 适应 / 1:1）
        let bottom_layer = if !is_video || total > 1 {
            let mut ctrl = h_flex()
                .id("ql:ctrl")
                .h(px(36.))
                .px(px(4.))
                .gap(px(2.))
                .rounded(px(12.))
                .bg(capsule_bg)
                .border_1()
                .border_color(capsule_border)
                .shadow(capsule_shadow)
                .items_center()
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation());
            if total > 1 {
                ctrl = ctrl.child(
                    div()
                        .px(px(7.))
                        .text_size(px(11.5))
                        .text_color(capsule_muted)
                        .whitespace_nowrap()
                        .child(counter),
                );
                if !is_video {
                    ctrl = ctrl.child(div().w(px(1.)).h(px(16.)).mx(px(2.)).bg(capsule_sep));
                }
            }
            if !is_video {
                let zout_h = self.hover_value("ql:zoom-out");
                let zin_h = self.hover_value("ql:zoom-in");
                let fit_h = self.hover_value("ql:fit");
                let act_h = self.hover_value("ql:actual");
                ctrl = ctrl
                    .child(
                        div()
                            .id("ql:zoom-out")
                            .w(px(26.))
                            .h(px(26.))
                            .rounded(px(7.))
                            .bg(hsla(0., 0., 1., 0.14 * zout_h))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::ZoomOut, 13.5, capsule_fg))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("ql:zoom-out", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.overlay_zoom_step(false);
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("ql:zoom-pill")
                            .h(px(26.))
                            .px(px(6.))
                            .rounded(px(7.))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(11.5))
                            .text_color(capsule_fg)
                            .child(zoom_text)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.overlay_reset_fit();
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("ql:zoom-in")
                            .w(px(26.))
                            .h(px(26.))
                            .rounded(px(7.))
                            .bg(hsla(0., 0., 1., 0.14 * zin_h))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .child(icon_el(IconName::ZoomIn, 13.5, capsule_fg))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("ql:zoom-in", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.overlay_zoom_step(true);
                                cx.notify();
                            })),
                    )
                    .child(div().w(px(1.)).h(px(16.)).mx(px(2.)).bg(capsule_sep))
                    .child(
                        div()
                            .id("ql:fit")
                            .h(px(26.))
                            .px(px(8.))
                            .rounded(px(7.))
                            .bg(if !actual { hsla(0., 0., 1., 0.18) } else { hsla(0., 0., 1., 0.10 * fit_h) })
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(11.5))
                            .text_color(if !actual { capsule_fg } else { capsule_muted })
                            .child(crate::i18n::t("适应"))
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("ql:fit", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.overlay_reset_fit();
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("ql:actual")
                            .h(px(26.))
                            .px(px(8.))
                            .rounded(px(7.))
                            .bg(if actual { hsla(0., 0., 1., 0.18) } else { hsla(0., 0., 1., 0.10 * act_h) })
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(11.5))
                            .text_color(if actual { capsule_fg } else { capsule_muted })
                            .child("1:1")
                            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                this.set_hover_target("ql:actual", if *h { 1. } else { 0. });
                                cx.notify();
                            }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.overlay_set_actual();
                                cx.notify();
                            })),
                    );
            }
            Some(
                h_flex()
                    .absolute()
                    .bottom(px(16.))
                    .left_0()
                    .right_0()
                    .justify_center()
                    .child(ctrl),
            )
        } else {
            None
        };
        let mut chrome = if split {
            let mut chrome = div()
                .id("ql:chrome")
                .absolute()
                .left(px(dst_x + 1.0))
                .top(px(dst_y + 1.0))
                .w(px(card_w - 2.0))
                .h(px(card_h - 2.0));
            if let Some(top) = top_overlay {
                chrome = chrome.child(top);
            }
            if let Some(nav) = nav_prev {
                chrome = chrome.child(nav);
            }
            if let Some(nav) = nav_next {
                chrome = chrome.child(nav);
            }
            if let Some(bottom) = bottom_layer {
                chrome = chrome.child(bottom);
            }
            Some(chrome)
        } else {
            if let Some(top) = top_overlay {
                body = body.child(top);
            }
            if let Some(nav) = nav_prev {
                body = body.child(nav);
            }
            if let Some(nav) = nav_next {
                body = body.child(nav);
            }
            if let Some(bottom) = bottom_layer {
                body = body.child(bottom);
            }
            None
        };

        let card = v_flex()
            .id("ql:card")
            .absolute()
            .left(px(dst_x))
            .top(px(dst_y))
            .w(px(card_w))
            .h(px(card_h))
            .rounded(px(RADIUS_DIALOG))
            .bg(body_bg)
            .border_1()
            .border_color(if p.is_dark { hsla(0., 0., 1., 0.12) } else { p.border })
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(body);

        let alpha = crate::motion::overlay_frame(prog).alpha;
        let backdrop = self.quicklook_backdrop.as_ref().and_then(|b| {
            let same = (b.viewport_w - self.viewport_w).abs() < 1.0
                && (b.viewport_h - self.viewport_h).abs() < 1.0;
            same.then(|| b.image.clone())
        });
        // 中性遮罩，且只允许一层背景：有定格图 → 图 + 中性 tint；
        // 无定格图（抓取失败/尺寸变化）→ 只铺单层 scrim_bg，绝不双叠。
        // macOS 的原生 within-window 虚化层是真实背景，同样按「有背景」走轻 tint。
        let native_blur = crate::quicklook_glass::supported() && crate::palette::glass_enabled();
        let has_backdrop = backdrop.is_some() || native_blur;
        let (scrim_alpha, tint_alpha) = scrim_alphas(has_backdrop, p.is_dark, alpha);
        let scrim_bg = hsla(0., 0., 0.02, scrim_alpha);
        let tint = hsla(0., 0., 0.02, tint_alpha);
        let mut scrim = crate::ui::shared::modal_shell::backdrop(scrim_bg)
            .id("ql:scrim")
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _: &MouseDownEvent, _, cx| {
                // 新一次点遮罩开始：清掉上一次拖拽标记，下一次点击即可正常关闭。
                if let Some(ov) = &mut this.modal.overlay {
                    ov.viewer.drag = None;
                    ov.viewer.dragged = false;
                }
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                // 从图片拖出到遮罩松手时不要误关快看。
                let dragged = this
                    .modal
                    .overlay
                    .as_ref()
                    .map(|ov| ov.viewer.dragged)
                    .unwrap_or(false);
                if let Some(ov) = &mut this.modal.overlay {
                    ov.viewer.drag = None;
                    ov.viewer.dragged = false;
                }
                if !dragged {
                    this.close_preview();
                    this.grid_focus.focus(window, cx);
                }
                cx.notify();
            }));
        if let Some(image) = backdrop {
            // 定格画面只作背景；窗口尺寸变化时直接丢弃，回到纯色遮罩，避免拉伸错位。
            scrim = scrim.child(
                img(image)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .opacity(alpha),
            );
        }
        scrim = scrim.child(crate::ui::shared::modal_shell::backdrop(tint)).child(card);
        let base = div()
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| {
                if let Some(ov) = &mut this.modal.overlay {
                    ov.viewer.drag = None;
                    ov.viewer.dragged = false;
                }
                cx.notify();
            }))
            .child(scrim);
        if split {
            (
                Some(base.into_any_element()),
                chrome.map(|c| c.into_any_element()),
            )
        } else {
            (None, Some(base.into_any_element()))
        }
    }

    pub(super) fn quicklook_icon_button(
        &self,
        key: &'static str,
        icon: IconName,
        hover: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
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
            .bg(alpha_mul(p.hover, hover))
            .child(icon_el(icon, 14., p.text_secondary))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                cx.notify();
            }))
    }

    /// 快看左右切图按钮：自带半透明墨色圆底 + 亮描边，
    /// 无论压在亮图还是暗图上都清晰可见、易点击。
    pub(super) fn quicklook_nav_button(
        &self,
        key: &'static str,
        icon: IconName,
        hover: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(key)
            .w(px(38.))
            .h(px(38.))
            .rounded(px(19.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(hsla(0., 0., 0.05, 0.5 + 0.2 * hover))
            .border_1()
            .border_color(hsla(0., 0., 1., 0.38 + 0.24 * hover))
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.32),
                offset: point(px(0.), px(4.)),
                blur_radius: px(14.),
                spread_radius: px(0.),
                inset: false,
            }])
            .child(icon_el(icon, 18., hsla(0., 0., 1., 0.96)))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                this.set_hover_target(key, if *h { 1. } else { 0. });
                cx.notify();
            }))
    }

    pub(crate) fn overlay_icon_button(
        &self,
        key: &str,
        icon: IconName,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        self.overlay_icon_button_tinted(key, icon, hsla(0., 0., 0.94, 1.), cx)
    }

    pub(super) fn overlay_icon_button_tinted(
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

    // ---------- 文章阅读页（叠层） ----------
}
