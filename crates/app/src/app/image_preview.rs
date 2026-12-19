//! Main-window preview coordination.

use crate::ui::shortcuts::command_combo_label;
use crate::*;

impl AppView {
    /// 快照正文图片灯箱：与图库快看同款的遮罩 + 卡片 + 缩放/拖动/双击交互（单图、无切图）。
    pub(crate) fn render_image_preview(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let now = Instant::now();
        let (path, prog) = {
            let st = self.modal.image_preview.as_ref()?;
            (st.path.clone(), st.anim.value(now).clamp(0.0, 1.0))
        };
        let p = self.palette;
        let adopt_entry = self.image_preview_adopt_entry();
        let can_pick_images = adopt_entry.is_some();
        let frame = crate::motion::overlay_frame(prog);
        let (_, _, card_w, card_h) =
            crate::ui::overlay::quicklook_card_rect(self.viewport_w, self.viewport_h);
        let header_h = 44.0;
        let actual_mode = self.image_preview_is_actual();
        let zoom_text = self.image_preview_zoom_text();
        let fit_label = format!(
            "{} ({})",
            if actual_mode { crate::i18n::t("适应窗口") } else { crate::i18n::t("实际大小") },
            command_combo_label("view.zoom_reset")
        );
        let title = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| crate::i18n::t("图片预览").to_string());

        let adopt_button = adopt_entry.map(|(article_id, dest, state)| {
            let key = "sp:adopt";
            let label = crate::image_adopt::adopt_entry_label(state.as_ref());
            let hover = self.hover_value(key);
            div()
                .id(key)
                .h(px(28.))
                .px(px(8.))
                .rounded(px(6.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .cursor_pointer()
                .bg(alpha_mul(p.hover, hover))
                .text_size(px(11.5))
                .text_color(p.text_secondary)
                .child(label)
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    this.set_hover_target(key, if *hovered { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.request_adopt_article_image(article_id.clone(), dest.clone(), cx);
                    cx.notify();
                }))
        });
        let pick_button = can_pick_images.then(|| {
            let key = "sp:pick";
            let hover = self.hover_value(key);
            div()
                .id(key)
                .h(px(28.))
                .px(px(8.))
                .rounded(px(6.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .cursor_pointer()
                .bg(alpha_mul(p.hover, hover))
                .text_size(px(11.5))
                .text_color(p.text_secondary)
                .child(crate::i18n::t("挑选配图"))
                .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                    this.set_hover_target(key, if *hovered { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.close_image_preview();
                    this.open_image_pick_sheet(cx);
                }))
        });
        let mut header = h_flex()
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
                            .child(title),
                    ),
            );
        if let Some(button) = adopt_button {
            header = header.child(button);
        }
        if let Some(button) = pick_button {
            header = header.child(button);
        }
        let header = header.child(
            h_flex()
                .flex_shrink_0()
                .gap(px(3.))
                .items_center()
                .child(
                    self.snapshot_preview_icon_button("sp:zoom-out", IconName::ZoomOut, cx)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.image_preview_zoom_step(false);
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("sp:zoom-pill")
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
                            this.image_preview_reset_fit();
                            cx.notify();
                        })),
                )
                .child(
                    self.snapshot_preview_icon_button("sp:zoom-in", IconName::ZoomIn, cx)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.image_preview_zoom_step(true);
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .id("sp:fit")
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
                            this.image_preview_toggle_actual();
                            cx.notify();
                        })),
                )
                .child(
                    self.snapshot_preview_icon_button("sp:close", IconName::X, cx)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.close_image_preview();
                            cx.notify();
                        })),
                ),
        );

        let body_bg = if p.is_dark {
            crate::palette::mix(p.canvas, p.raised, 0.55)
        } else {
            p.canvas
        };
        let viewer = crate::ui::image_viewer::ImageViewerCanvas {
            id: "sp:canvas",
            surface: crate::ui::image_viewer::ViewerSurface::ImagePreview,
            asset: crate::ui::image_viewer::ViewerAsset::Path(path),
            image_radius: 8.0,
            image_border: None,
            image_shadow: true,
            reveal: None,
            placeholder_colors: (p.subtle, p.subtle),
            body_bg,
            media_notes: false,
            image_offset_x: 0.0,
            image_opacity: 1.0,
        };
        let body = self
            .render_image_viewer_canvas(viewer, cx)
            .flex_1()
            .min_h(px(0.))
            .rounded_b(px(crate::palette::inner_border_radius(
                crate::palette::RADIUS_DIALOG,
                1.0,
            )));

        let card = v_flex()
            .id("sp:card")
            .w(px(card_w))
            .h(px(card_h))
            .rounded(px(crate::palette::RADIUS_DIALOG))
            .overflow_hidden()
            .bg(p.raised)
            .border_1()
            .border_color(p.border)
            .shadow(crate::ui::widgets::popup_shadow(p.is_dark))
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_move(|_, _, cx| cx.stop_propagation())
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(header)
            .child(body);

        let alpha = frame.alpha;
        let scrim_bg = hsla(0., 0., 0.02, (if p.is_dark { 0.50 } else { 0.16 }) * alpha);
        let mut scrim = crate::ui::shared::modal_shell::backdrop(scrim_bg)
            .id("sp:scrim")
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    if let Some(st) = &mut this.modal.image_preview {
                        st.viewer.cancel_drag();
                    }
                    cx.notify();
                }),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                let dragged = this
                    .modal
                    .image_preview
                    .as_ref()
                    .map(|st| st.viewer.dragged)
                    .unwrap_or(false);
                if let Some(st) = &mut this.modal.image_preview {
                    st.viewer.cancel_drag();
                }
                if !dragged {
                    this.close_image_preview();
                }
                cx.notify();
            }));
        scrim = scrim.child(
            v_flex()
                .relative()
                .size_full()
                .items_center()
                .justify_center()
                .opacity(alpha)
                .pt(px(frame.translate_y))
                .child(card),
        );
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if let Some(st) = &mut this.modal.image_preview {
                        st.viewer.drag_end();
                    }
                    cx.notify();
                }))
                .child(scrim),
        )
    }
}
