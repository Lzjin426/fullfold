//! Main-window preview coordination.

use crate::*;

impl AppView {
    /// 快照正文图片灯箱：与图库快看同款的遮罩 + 卡片 + 缩放/拖动/双击交互（单图、无切图）。
    pub(crate) fn render_image_preview(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let now = Instant::now();
        let (path, zoom, pan, actual, prog, img_size, quiet_meta, info_open) = {
            let st = self.modal.image_preview.as_ref()?;
            let quiet_meta = match st.anchor {
                ImagePreviewAnchor::QuietGallery => {
                    st.quiet_index.map(|ix| (ix, self.quiet.flat.get(ix).cloned()))
                }
                _ => None,
            };
            (
                st.path.clone(),
                st.zoom,
                st.pan,
                st.actual,
                st.anim.value(now).clamp(0.0, 1.0),
                st.img_size,
                quiet_meta,
                st.info_open,
            )
        };
        let p = self.palette;
        let frame = crate::motion::overlay_frame(prog);
        let (_, _, card_w, card_h) =
            crate::ui::overlay::quicklook_card_rect(self.viewport_w, self.viewport_h);
        let header_h = 44.0;
        let body_h = (card_h - header_h).max(120.0);
        let max_w = (card_w - 24.0).max(120.0);
        let max_h = (body_h - 24.0).max(100.0);
        let (img_w, img_h, fit, has_size) = match img_size {
            Some((w, h)) => {
                let fit = (max_w / w).min(max_h / h).max(0.001);
                (w, h, fit, true)
            }
            // SVG 等解不出像素尺寸：按适配框等比展示，zoom 相对适配比例。
            None => (max_w, max_h, 1.0, false),
        };
        let actual_mode = actual && has_size;
        let scale = if actual_mode { zoom } else { fit * zoom };
        let block_w = (img_w * scale).max(40.0);
        let block_h = (img_h * scale).max(40.0);
        let can_pan = block_w > card_w - 0.5 || block_h > body_h - 0.5;
        let zoom_text = crate::ui::detail_view::zoom_label(actual_mode, zoom, fit);
        let fit_label = format!(
            "{} ({})",
            if actual_mode { "适应窗口" } else { "实际大小" },
            crate::ui::shortcuts::combo_label("0", cfg!(target_os = "macos"))
        );
        let title = quiet_meta
            .as_ref()
            .and_then(|(_, image)| image.as_ref().map(|i| i.name.clone()))
            .unwrap_or_else(|| {
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "图片预览".to_string())
            });
        // Quiet 灯箱：上一张/下一张（与正常库 QuickLook 相同的 ←/→ 语义）+ 「i / n」计数。
        let quiet_nav = quiet_meta.as_ref().map(|(ix, _)| (*ix, self.quiet.flat.len()));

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
                            .child(title),
                    ),
            );
        let mut header = header;
        if let Some((ix, total)) = quiet_nav {
            header = header
                .child(
                    div()
                        .flex_shrink_0()
                        .px(px(6.))
                        .text_size(px(11.5))
                        .text_color(p.text_tertiary)
                        .child(format!("{} / {}", ix + 1, total)),
                )
                .child(
                    self.snapshot_preview_icon_button("sp:prev", IconName::ChevronLeft, cx)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.quiet_preview_step(-1, cx);
                        })),
                )
                .child(
                    self.snapshot_preview_icon_button("sp:next", IconName::ChevronRight, cx)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.quiet_preview_step(1, cx);
                        })),
                )
                .child(
                    self.snapshot_preview_icon_button(
                        "sp:info",
                        if info_open {
                            IconName::PanelRightClose
                        } else {
                            IconName::PanelRightOpen
                        },
                        cx,
                    )
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        if let Some(st) = &mut this.modal.image_preview {
                            st.info_open = !st.info_open;
                        }
                        cx.notify();
                    })),
                );
        }
        let header = header.child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(3.))
                    .items_center()
                    .child(
                        self.snapshot_preview_icon_button("sp:zoom-out", IconName::ZoomOut, cx)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                if let Some(st) = &mut this.modal.image_preview {
                                    st.zoom = (st.zoom * 0.9).clamp(0.25, 4.0);
                                }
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
                                if let Some(st) = &mut this.modal.image_preview {
                                    st.actual = false;
                                    st.zoom = 1.0;
                                    st.pan = point(px(0.), px(0.));
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        self.snapshot_preview_icon_button("sp:zoom-in", IconName::ZoomIn, cx)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                if let Some(st) = &mut this.modal.image_preview {
                                    st.zoom = (st.zoom * 1.1).clamp(0.25, 4.0);
                                }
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
                                if let Some(st) = &mut this.modal.image_preview {
                                    st.actual = !st.actual;
                                    st.zoom = 1.0;
                                    st.pan = point(px(0.), px(0.));
                                }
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
        let quiet_menu = quiet_meta.as_ref().and_then(|(_, image)| {
            image.as_ref().map(|img| {
                (
                    img.abs_path(
                        self.quiet.root
                            .as_deref()
                            .unwrap_or_else(|| std::path::Path::new(".")),
                    ),
                    img.name.clone(),
                    img.rel.clone(),
                )
            })
        });
        let image_box = div()
            .id("sp:img")
            .relative()
            .w(px(block_w))
            .h(px(block_h))
            .left(pan.x)
            .top(pan.y)
            .rounded(px(8.))
            .overflow_hidden()
            .shadow(crate::ui::widgets::popup_shadow(p.is_dark))
            .when(quiet_menu.is_some(), |d| {
                let (abs, name, rel) = quiet_menu.clone().expect("checked");
                d.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.navigation.context_menu = Some(crate::ContextMenu {
                            kind: ContextMenuKind::QuietPreview {
                                abs: abs.clone(),
                                name: name.clone(),
                                rel: rel.clone(),
                            },
                            pos: ev.position,
                        });
                        cx.notify();
                    }),
                )
            })
            .on_click(cx.listener(|this, ev: &ClickEvent, _, cx| {
                cx.stop_propagation();
                if ev.click_count() >= 2 {
                    if let Some(st) = &mut this.modal.image_preview {
                        st.zoom = if (st.zoom - 1.0).abs() < 0.15 { 2.0 } else { 1.0 };
                        st.actual = false;
                        st.pan = point(px(0.), px(0.));
                    }
                    cx.notify();
                }
            }))
            .child(
                img(path)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .rounded(px(8.))
                    .object_fit(ObjectFit::Contain)
                    .image_cache(&self.library.image_cache),
            );

        let mut body = div()
            .relative()
            .flex_1()
            .min_h(px(0.))
            .overflow_hidden()
            .rounded_b(px(crate::palette::inner_border_radius(
                crate::palette::RADIUS_DIALOG,
                1.0,
            )))
            .bg(body_bg)
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                if let Some(st) = &mut this.modal.image_preview {
                    let dy = match ev.delta {
                        ScrollDelta::Lines(d) => d.y,
                        ScrollDelta::Pixels(d) => d.y.as_f32() / 40.0,
                    };
                    st.zoom = (st.zoom * (1.0 + dy * 0.08)).clamp(0.25, 4.0);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    if !can_pan {
                        return;
                    }
                    if let Some(st) = &mut this.modal.image_preview {
                        st.drag = Some(ev.position);
                        st.dragged = false;
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                if !can_pan {
                    return;
                }
                if let Some(st) = &mut this.modal.image_preview {
                    if let Some(last) = st.drag {
                        let dx = ev.position.x - last.x;
                        let dy = ev.position.y - last.y;
                        if dx.as_f32().abs() > 2.0 || dy.as_f32().abs() > 2.0 {
                            st.dragged = true;
                        }
                        st.pan = point(st.pan.x + dx, st.pan.y + dy);
                        st.drag = Some(ev.position);
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if let Some(st) = &mut this.modal.image_preview {
                        st.drag = None;
                    }
                    cx.notify();
                }),
            );
        body = body.child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(image_box),
        );
        // Quiet 只读信息栏：路径 / 尺寸 / 大小 / 所属文档（可定位到文件管理器）。
        if let Some((ix, image)) = quiet_meta.as_ref() {
            if info_open {
                body = body.child(self.render_quiet_preview_info(*ix, image.as_ref(), cx));
            }
        }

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
                        st.drag = None;
                        st.dragged = false;
                    }
                    cx.notify();
                }),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                let dragged = this
                    .modal.image_preview
                    .as_ref()
                    .map(|st| st.dragged)
                    .unwrap_or(false);
                if let Some(st) = &mut this.modal.image_preview {
                    st.drag = None;
                    st.dragged = false;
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
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseUpEvent, _, cx| {
                        if let Some(st) = &mut this.modal.image_preview {
                            st.drag = None;
                        }
                        cx.notify();
                    }),
                )
                .child(scrim),
        )
    }

}
