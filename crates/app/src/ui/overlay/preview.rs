//! Overlay preview.

use super::*;

impl AppView {
    // ---------- 高清空格大图预览 ----------

    pub fn render_overlay(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let mode = self.modal.overlay.as_ref()?.mode;
        if mode == crate::PreviewMode::Detail {
            // 详情是内嵌工作区，由 content.rs 渲染，不是全窗浮层。
            return None;
        }
        let now = Instant::now();
        let (prog, index, zoom, pan, actual) = {
            let ov = self.modal.overlay.as_ref()?;
            (
                ov.anim.value(now).clamp(0.0, 1.0),
                ov.index,
                ov.zoom,
                ov.pan,
                ov.actual,
            )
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
        let (img_w, img_h) = self.preview_dims(index);
        let reveal = self.preview_reveal_target(index);

        let (_, _, card_w, card_h) = quicklook_card_rect(self.viewport_w, self.viewport_h);
        let header_h = 44.0;
        let body_h = (card_h - header_h).max(120.0);

        let asset = self.preview_asset_state(index);
        let fit_label = format!(
            "{} ({})",
            if actual { "适应窗口" } else { "实际大小" },
            current_combo_label("0")
        );
        // 「适应」模式的倍率是相对适配比例，不是真实像素百分比：
        // 药丸在适应态显示「适应」（或真实像素比），1:1 才显示 100%。
        let max_w = (card_w - 24.0).max(120.0);
        let max_h = (body_h - 24.0).max(100.0);
        let fit = (max_w / img_w).min(max_h / img_h).max(0.001);
        let zoom_text = zoom_label(actual, zoom, fit);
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
                                this.toggle_preview_actual();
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

        // 网页演示版没有原生虚化/定格背景：主体与卡片改用半透明玻璃雾，
        // 让背后的瀑布流隐约透出，贴近真机空格快看的透明毛玻璃手感。
        #[cfg(target_family = "wasm")]
        let (body_bg, card_bg) = if p.is_dark {
            (
                crate::palette::transparent(),
                crate::palette::with_alpha(0x161618, 0.86),
            )
        } else {
            (
                crate::palette::transparent(),
                crate::palette::with_alpha(0xFFFFFF, 0.84),
            )
        };
        #[cfg(not(target_family = "wasm"))]
        let (body_bg, card_bg) = (
            if p.is_dark {
                mix(p.canvas, p.raised, 0.55)
            } else {
                p.canvas
            },
            p.raised,
        );
        // 只有图片放大溢出时才允许拖拽。
        let can_pan = {
            let scale = if actual { zoom } else { fit * zoom };
            img_w * scale > card_w + 0.5 || img_h * scale > body_h + 0.5
        };
        let mut body = div()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .overflow_hidden()
            .rounded_b(px(inner_border_radius(RADIUS_DIALOG, 1.0)))
            .bg(body_bg)
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                let delta = ev.delta.pixel_delta(px(40.));
                let zoom_modifier = ev.modifiers.control || ev.modifiers.platform;
                this.overlay_scroll(
                    (delta.x.as_f32(), delta.y.as_f32()),
                    (ev.position.x.as_f32(), ev.position.y.as_f32()),
                    zoom_modifier,
                );
                cx.notify();
            }))
            .on_pinch(cx.listener(|this, ev: &PinchEvent, _, cx| {
                this.overlay_pinch(
                    ev.delta,
                    (ev.position.x.as_f32(), ev.position.y.as_f32()),
                );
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
                let Some(last) = this.modal.overlay.as_ref().and_then(|ov| ov.drag) else {
                    return;
                };
                let dx = ev.position.x - last.x;
                let dy = ev.position.y - last.y;
                if let Some(ov) = &mut this.modal.overlay {
                    if dx.as_f32().abs() > 2.0 || dy.as_f32().abs() > 2.0 {
                        ov.dragged = true;
                    }
                    ov.drag = Some(ev.position);
                }
                this.overlay_pan_drag((dx.as_f32(), dy.as_f32()));
                cx.notify();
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
        // 只有非 Ready 态才铺占位底色；真实图片自己就是整块内容，
        // 外层再垫直角底色会在圆角外缘渗出四角。
        let image_bg = if matches!(&asset, crate::PreviewAssetState::Ready { .. }) {
            crate::palette::transparent()
        } else {
            mix(c0, c1, 0.25)
        };
        let mut image_box = div()
            .id("ql:img")
            .relative()
            .w(px(block_w))
            .h(px(block_h))
            .left(pan.x)
            .top(pan.y)
            .rounded(px(8.))
            .bg(image_bg)
            .overflow_hidden()
            .shadow(popup_shadow(p.is_dark))
            .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                cx.stop_propagation();
                if ev.click_count() >= 2 {
                    this.overlay_double_click();
                    cx.notify();
                }
            }));
        image_box = image_box.child(self.preview_asset_card(asset, 8.0, reveal.clone(), cx));
        body = body.child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(image_box),
        );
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
            .bg(card_bg)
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
        // 网页版把遮罩收薄成一层通透暗雾：瀑布流仍能隐约看见，
        // 焦点交给卡片本身，而不是压成一块实心黑。
        #[cfg(target_family = "wasm")]
        let (scrim_alpha, tint_alpha) = if p.is_dark {
            (scrim_alpha * 0.68, tint_alpha)
        } else {
            (scrim_alpha * 0.78, tint_alpha)
        };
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
                    ov.drag = None;
                    ov.dragged = false;
                }
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                // 从图片拖出到遮罩松手时不要误关快看。
                let dragged = this
                    .modal.overlay
                    .as_ref()
                    .map(|ov| ov.dragged)
                    .unwrap_or(false);
                if let Some(ov) = &mut this.modal.overlay {
                    ov.drag = None;
                    ov.dragged = false;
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
                        ov.drag = None;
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
