//! Overlay preview.

use super::*;

impl AppView {
    // ---------- 高清空格大图预览 ----------

    pub fn render_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        if self.apple_content_unverified() {
            return None;
        }
        let mode = self.modal.overlay.as_ref()?.mode;
        if mode == crate::PreviewMode::Detail {
            // 详情是内嵌工作区，由 content.rs 渲染，不是全窗浮层。
            return None;
        }
        let now = Instant::now();
        let (prog, index) = {
            let ov = self.modal.overlay.as_ref()?;
            (ov.anim.value(now).clamp(0.0, 1.0), ov.index)
        };
        let p = self.palette;
        let total = self.preview_len();
        if total == 0 {
            return None;
        }
        let index = index.min(total - 1);
        let title = self.preview_title(index);
        let counter = format!("{} / {}", index + 1, total);
        let (c0, c1) = self.preview_placeholder_colors(index);
        let reveal = self.preview_reveal_target(index);

        let (_, _, card_w, card_h) = quicklook_card_rect(self.viewport_w, self.viewport_h);
        let header_h = 44.0;

        let is_video = self.preview_media_is_video(index);
        let asset = if is_video {
            crate::PreviewAssetState::Placeholder
        } else {
            let asset = self.preview_asset_state(index);
            self.hold_preview_asset(&asset, cx);
            asset
        };
        let actual = self.overlay_is_actual();
        let fit_label = format!(
            "{} ({})",
            if actual { crate::i18n::t("适应窗口") } else { crate::i18n::t("实际大小") },
            command_combo_label("view.zoom_reset")
        );
        let zoom_text = self.overlay_zoom_text();
        let close_key = "ql:close";
        let expand_key = "ql:expand";
        let prev_key = "ql:prev";
        let next_key = "ql:next";
        let close_hover = self.hover_value(close_key);
        let expand_hover = self.hover_value(expand_key);
        let prev_hover = self.hover_value(prev_key);
        let next_hover = self.hover_value(next_key);

        let header = h_flex()
            .flex_shrink_0()
            .h(px(header_h))
            .px(px(12.))
            .gap(px(6.))
            .items_center()
            .border_b_1()
            .border_color(p.divider)
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .items_center()
                    .child(
                        div()
                            .min_w(px(0.))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.text)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(title.clone()),
                    ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(3.))
                    .items_center()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_tertiary)
                            .mr(px(3.))
                            .child(counter.clone()),
                    )
                    .child(self.quicklook_icon_button("ql:zoom-out", IconName::ZoomOut, self.hover_value("ql:zoom-out"), cx).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.overlay_zoom_step(false);
                        cx.notify();
                    })))
                    .child(
                        div()
                            .id("ql:zoom-pill")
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
                            })),
                    )
                    .child(self.quicklook_icon_button("ql:zoom-in", IconName::ZoomIn, self.hover_value("ql:zoom-in"), cx).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.overlay_zoom_step(true);
                        cx.notify();
                    })))
                    .child(
                        div()
                            .id("ql:fit")
                            .h(px(28.))
                            .px(px(6.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .text_size(px(11.))
                            .text_color(p.text_secondary)
                            .child(fit_label)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.overlay_toggle_actual();
                                cx.notify();
                            })),
                    )
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_w(px(0.))
                    .justify_end()
                    .gap(px(2.))
                    .items_center()
                    .child(
                        self.quicklook_icon_button(expand_key, IconName::Expand, expand_hover, cx)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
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
                        self.quicklook_icon_button(close_key, IconName::X, close_hover, cx)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.close_preview();
                                cx.notify();
                            })),
                    ),
            );

        let body_bg = if p.is_dark {
            mix(p.canvas, p.raised, 0.55)
        } else {
            p.canvas
        };
        let mut body = if is_video {
            let body_h = (card_h - header_h - 16.0).max(120.0);
            div()
                .id("ql:video-body")
                .relative()
                .flex_1()
                .min_h(px(0.))
                .bg(body_bg)
                .rounded_b(px(inner_border_radius(RADIUS_DIALOG, 1.0)))
                .child(self.render_preview_video_stage(
                    index,
                    (card_w - 96.0).max(160.0),
                    body_h,
                    window,
                    cx,
                ))
        } else {
            let viewer = crate::ui::image_viewer::ImageViewerCanvas {
                id: "ql:canvas",
                surface: crate::ui::image_viewer::ViewerSurface::Overlay,
                asset: crate::ui::image_viewer::ViewerAsset::Preview(asset),
                image_radius: 8.0,
                image_border: None,
                image_shadow: true,
                reveal: reveal.clone(),
                placeholder_colors: (c0, c1),
                body_bg,
            };
            let mut b = self
                .render_image_viewer_canvas(viewer, cx)
                .flex_1()
                .min_h(px(0.))
                .rounded_b(px(inner_border_radius(RADIUS_DIALOG, 1.0)));
            if let Some(notice) = self.preview_apple_image_notice_overlay(index, cx) {
                b = b.child(notice);
            }
            b
        };
        body = body
            .child(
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
                    ),
            )
            .child(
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
                    ),
            );

        let card = v_flex()
            .id("ql:card")
            .w(px(card_w))
            .h(px(card_h))
            .rounded(px(RADIUS_DIALOG))
            .overflow_hidden()
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(popup_shadow(p.is_dark))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(header)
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
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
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
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if let Some(ov) = &mut this.modal.overlay {
                        ov.viewer.drag = None;
                    }
                    cx.notify();
                }))
                .child(scrim),
        )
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
