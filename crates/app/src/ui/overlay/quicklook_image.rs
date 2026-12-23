//! 图片 Space 快看：整窗原图上浮、轻压暗背景、圆形切图/关闭与底部深色缩放胶囊。
//!
//! 版式对齐 V9 主稿图片快看图：不再使用旧白色卡片与卡片顶栏；图片以整窗为中心，
//! 适应倍率预留四周安全边距给 Live 标识、圆形切图与缩放胶囊。缩放/平移/双击/拖拽/
//! 切图与关闭绑定全部复用原图片查看器状态机与快捷键路由。

use super::*;

impl AppView {
    pub(super) fn render_image_quicklook_overlay(
        &mut self,
        index: usize,
        total: usize,
        fx: &crate::ui::preview_fx::PreviewImageFx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        if total == 0 || self.preview_media_is_video(index) {
            return None;
        }
        let index = index.min(total - 1);
        let ctrl_slot = self
            .modal
            .overlay
            .as_ref()
            .map(|ov| ov.quicklook_glass.ctrl_rect.clone());
        let asset = self.preview_asset_state(index, cx);
        self.hold_preview_asset(&asset, cx);
        self.hold_preview_prev_texture(fx.prev_texture.as_deref(), cx);
        let shown_image = self.preview_shown_image_rect();
        let fly_rect = if fx.fly_active {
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
        let reveal = self.preview_reveal_target(index);
        let (c0, c1) = self.preview_placeholder_colors(index);
        let alpha = crate::motion::overlay_frame(fx.progress).alpha;

        // 背景只保留一层：有定格图时「定格图 + 轻 tint」，否则直接一层轻 tint 透出应用窗口。
        let backdrop = self.quicklook_backdrop.as_ref().and_then(|b| {
            let same = (b.viewport_w - self.viewport_w).abs() < 1.0
                && (b.viewport_h - self.viewport_h).abs() < 1.0;
            same.then(|| b.image.clone())
        });
        let scrim_color = crate::palette::with_alpha(
            0x171C24,
            crate::ui::overlay::quicklook_image_scrim_alpha(alpha),
        );
        let mut background = div().id("ql:scrim").absolute().inset_0().size_full();
        if let Some(image) = backdrop {
            background = background.child(
                img(image)
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .opacity(alpha),
            );
        }
        background = background.child(crate::ui::shared::modal_shell::backdrop(scrim_color));

        let viewer = crate::ui::image_viewer::ImageViewerCanvas {
            id: "ql:canvas",
            surface: crate::ui::image_viewer::ViewerSurface::Overlay,
            asset: crate::ui::image_viewer::ViewerAsset::Preview(asset.clone()),
            image_radius: QUICKLOOK_IMAGE_RADIUS,
            image_border: None,
            image_shadow: true,
            reveal,
            placeholder_colors: (c0, c1),
            body_bg: crate::palette::transparent(),
            media_notes: true,
            image_offset_x: fx.switch_x,
            image_opacity: if fly_active { 0.0 } else { fx.switch_alpha },
        };
        let mut stage = div()
            .id("ql:stage")
            .absolute()
            .inset_0()
            .size_full()
            .on_click(cx.listener(|this, ev: &ClickEvent, window, cx| {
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
                let pointer = (ev.position().x.as_f32(), ev.position().y.as_f32());
                let inside_image = this.preview_shown_image_rect().is_some_and(|r| {
                    pointer.0 >= r.x
                        && pointer.0 <= r.x + r.w
                        && pointer.1 >= r.y
                        && pointer.1 <= r.y + r.h
                });
                if !dragged && !inside_image {
                    this.close_preview();
                    this.grid_focus.focus(window, cx);
                }
                cx.notify();
            }));
        if let Some((prev_path, prev_a)) = fx.prev_fade.clone() {
            stage = stage.child(
                crate::ui::widgets::asset_img(prev_path.as_path())
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .image_cache(&self.library.reader_image_cache)
                    .opacity(prev_a),
            );
        }
        stage = stage.child(
            self.render_image_viewer_canvas(viewer, window, cx)
                .absolute()
                .inset_0()
                .size_full(),
        );
        if fly_active {
            if let Some(rect) = fly_rect {
                stage = stage.child(self.render_preview_fly_layer(
                    asset,
                    rect,
                    fly_opacity,
                    (0.0, 0.0),
                    5.0,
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
        if let Some(live_stage) = self.render_apple_live_stage(
            index,
            crate::ui::overlay::live_photo::AppleLiveSurface::QuickLook,
            cx,
        ) {
            stage = stage.child(live_stage);
        }

        // 圆形控件：深色半透明墨底 + 白色图标，明暗背景上都保持足够对比。
        let circle_fg = hsla(0., 0., 1., 0.97);
        let circle_bg = |hover: f32| {
            crate::palette::with_alpha(0x16181D, 0.65 + 0.15 * hover.clamp(0., 1.))
        };
        let close_hover = self.hover_value("ql:close");
        let close_right = crate::ui::overlay::quicklook_close_right_inset();
        let close_btn = div()
            .id("ql:close")
            .occlude()
            .w(px(QUICKLOOK_IMAGE_CLOSE_SIZE))
            .h(px(QUICKLOOK_IMAGE_CLOSE_SIZE))
            .rounded(px(QUICKLOOK_IMAGE_CLOSE_SIZE * 0.5))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(circle_bg(close_hover))
            .child(icon_el(IconName::X, 15., circle_fg))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target("ql:close", if *h { 1. } else { 0. });
                cx.notify();
            }))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.close_preview();
                this.grid_focus.focus(window, cx);
                cx.notify();
            }));

        let agent_key = "ql:copy-agent";
        let agent_hover = self.hover_value(agent_key);
        let agent_shortcut = command_combo_label("item.copy_ai");
        let agent_btn = div()
            .id(agent_key)
            .relative()
            .occlude()
            .w(px(QUICKLOOK_IMAGE_CLOSE_SIZE))
            .h(px(QUICKLOOK_IMAGE_CLOSE_SIZE))
            .rounded(px(QUICKLOOK_IMAGE_CLOSE_SIZE * 0.5))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(circle_bg(agent_hover))
            .child(icon_el(IconName::Sparkles, 15., circle_fg))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                this.set_hover_target(agent_key, if *h { 1. } else { 0. });
                if *h {
                    this.tip_enter("preview", agent_key);
                } else {
                    this.tip_leave("preview", agent_key);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.tip_press("preview", agent_key);
                    cx.notify();
                }),
            )
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                this.copy_ai_detail_preview(cx);
            }));
        let agent_btn = with_icon_tip(
            agent_btn,
            &self.palette,
            self.active_tip(),
            agent_key,
            TipPlacement::BelowRight,
            crate::i18n::t("复制给 Agent"),
            Some(agent_shortcut.as_str()),
        );
        let top_right_controls = h_flex()
            .absolute()
            .top(px(QUICKLOOK_IMAGE_CLOSE_INSET))
            .right(px(close_right))
            .gap(px(QUICKLOOK_IMAGE_AGENT_GAP))
            .items_center()
            .child(agent_btn)
            .child(close_btn);

        let mut overlay = div()
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if let Some(ov) = &mut this.modal.overlay {
                        ov.viewer.drag = None;
                    }
                    cx.notify();
                }),
            )
            .child(background)
            .child(stage)
            .child(top_right_controls);
        if total > 1 {
            let prev_hover = self.hover_value("ql:prev");
            let next_hover = self.hover_value("ql:next");
            let prev_btn = div()
                .id("ql:prev")
                .occlude()
                .w(px(QUICKLOOK_IMAGE_STEP_SIZE))
                .h(px(QUICKLOOK_IMAGE_STEP_SIZE))
                .rounded(px(QUICKLOOK_IMAGE_STEP_SIZE * 0.5))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(circle_bg(prev_hover))
                .child(icon_el(IconName::ChevronLeft, 18., circle_fg))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("ql:prev", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.preview_step(-1, cx);
                }));
            let next_btn = div()
                .id("ql:next")
                .occlude()
                .w(px(QUICKLOOK_IMAGE_STEP_SIZE))
                .h(px(QUICKLOOK_IMAGE_STEP_SIZE))
                .rounded(px(QUICKLOOK_IMAGE_STEP_SIZE * 0.5))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(circle_bg(next_hover))
                .child(icon_el(IconName::ChevronRight, 18., circle_fg))
                .on_hover(cx.listener(|this, h: &bool, _, cx| {
                    this.set_hover_target("ql:next", if *h { 1. } else { 0. });
                    cx.notify();
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.preview_step(1, cx);
                }));
            overlay = overlay
                .child(
                    div()
                        .absolute()
                        .left(px(QUICKLOOK_IMAGE_STEP_INSET))
                        .top_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                        .child(prev_btn),
                )
                .child(
                    div()
                        .absolute()
                        .right(px(QUICKLOOK_IMAGE_STEP_INSET))
                        .top_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                        .child(next_btn),
                );
        }

        let ctrl = self.image_zoom_controls(index, total, true, cx);
        overlay = overlay.child(
            h_flex()
                .absolute()
                .bottom(px(QUICKLOOK_IMAGE_CTRL_BOTTOM))
                .left_0()
                .right_0()
                .justify_center()
                .child(ctrl),
        );
        // 把本帧实测的主图与控件保护区写回覆盖层，供原生虚化层挖空（下一帧同步）。
        let image_rect = if fly_active {
            fly_rect
        } else {
            shown_image.map(|mut rect| {
                rect.x += fx.switch_x;
                rect
            })
        };
        let ctrl_rect = ctrl_slot.as_ref().and_then(|slot| slot.get());
        let holes = image_quicklook_glass_holes(
            self.viewport_w,
            self.viewport_h,
            total,
            image_rect,
            ctrl_rect,
        );
        if let Some(ov) = &mut self.modal.overlay {
            if ov.quicklook_glass.holes != holes {
                ov.quicklook_glass.holes = holes;
            }
        }
        Some(overlay)
    }
}

impl AppView {
    pub(crate) fn image_zoom_controls(&mut self, index: usize, total: usize, quicklook: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = self.palette;
        let fit = self.overlay_is_fit();
        let actual = self.overlay_is_actual();
        // 仅当前查看的是透明图时提供「切反色底」；非透明图/动图回退静态首帧按同一判定。
        let image_transparent = {
            let asset = self.preview_asset_state(index, cx);
            crate::transparency::preview_asset_has_transparency(&asset)
        };
        let zoom_text = self
            .viewer_viewport(crate::ui::image_viewer::ViewerSurface::Overlay)
            .map(|vp| {
                let s = self.viewer_scale(crate::ui::image_viewer::ViewerSurface::Overlay, &vp);
                format!("{}%", (s * 100.0).round().max(1.0) as u32)
            })
            .unwrap_or_else(|| "100%".to_string());
        let capsule_sep = alpha_mul(white(), 0.20);
        let capsule_fg = white();
        let capsule_muted = alpha_mul(white(), 0.87);
        let mut ctrl = crate::ui::shared::pill::media_capsule();
        let ctrl_slot = self.modal.overlay.as_ref().filter(|_| quicklook)
            .map(|ov| ov.quicklook_glass.ctrl_rect.clone());
        if let Some(slot) = ctrl_slot.clone() {
            let weak = cx.weak_entity();
            let probe = canvas(
                move |bounds, _, cx| {
                    let rect = crate::ui::image_viewer::ViewerRect::new(
                        bounds.origin.x.as_f32(),
                        bounds.origin.y.as_f32(),
                        bounds.size.width.as_f32(),
                        bounds.size.height.as_f32(),
                    );
                    if slot.get() != Some(rect) {
                        slot.set(Some(rect));
                        let weak = weak.clone();
                        cx.defer(move |cx| {
                            let _ = weak.update(cx, |_, cx| cx.notify());
                        });
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .inset_0()
            .size_full();
            ctrl = ctrl.child(probe);
        }
        if quicklook && total > 1 {
            ctrl = ctrl
                .child(
                    div()
                        .min_w(px(49.))
                        .text_size(px(12.))
                        .text_color(capsule_muted)
                        .text_center()
                        .whitespace_nowrap()
                        .child(format!("{} / {}", index + 1, total)),
                )
                .child(div().w(px(1.)).h(px(15.)).bg(capsule_sep));
        }
        if quicklook && let Some(live) = self.render_apple_live_button(index, cx) {
            ctrl = ctrl.child(live).child(div().w(px(1.)).h(px(15.)).bg(capsule_sep));
        }
        let zout_h = self.hover_value("ql:zoom-out");
        let zin_h = self.hover_value("ql:zoom-in");
        let fit_h = self.hover_value("ql:fit");
        let act_h = self.hover_value("ql:actual");
        ctrl = ctrl
            .child(
                div()
                    .id("ql:zoom-out")
                    .w(px(24.))
                    .h(px(30.))
                    .rounded(px(7.))
                    .bg(hsla(0., 0., 1., 0.12 * zout_h))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::Minus, 15., capsule_fg))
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
                    .h(px(30.))
                    .min_w(px(34.))
                    .px(px(2.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .text_color(capsule_fg)
                    .whitespace_nowrap()
                    .child(zoom_text),
            )
            .child(
                div()
                    .id("ql:zoom-in")
                    .w(px(24.))
                    .h(px(30.))
                    .rounded(px(7.))
                    .bg(hsla(0., 0., 1., 0.12 * zin_h))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .child(icon_el(IconName::Plus, 15., capsule_fg))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        this.set_hover_target("ql:zoom-in", if *h { 1. } else { 0. });
                        cx.notify();
                    }))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.overlay_zoom_step(true);
                        cx.notify();
                    })),
            )
            .child(div().w(px(1.)).h(px(15.)).bg(capsule_sep))
            .child(
                div()
                    .id("ql:fit")
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .bg(hsla(
                        0.,
                        0.,
                        1.,
                        if fit { 0.12 } else { 0.12 * fit_h },
                    ))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(capsule_fg)
                    .whitespace_nowrap()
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
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .bg(hsla(
                        0.,
                        0.,
                        1.,
                        if actual { 0.12 } else { 0.12 * act_h },
                    ))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(capsule_fg)
                    .whitespace_nowrap()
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
        if crate::ui::checkerboard::checkerboard_toggle_visible(image_transparent) {
            let toggle_key = "preview:checkerboard";
            let toggle_hover = self.hover_value(toggle_key);
            let inverted = self.overlay_checkerboard_inverted();
            let toggle_btn = div()
                .id(toggle_key)
                .relative()
                .w(px(24.))
                .h(px(30.))
                .rounded(px(7.))
                .bg(hsla(
                    0.,
                    0.,
                    1.,
                    if inverted { 0.20 } else { 0.12 * toggle_hover },
                ))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .focusable()
                .tab_index(0)
                .focus_visible(|s| s.bg(hsla(0., 0., 1., 0.24)))
                .aria_label(crate::i18n::t("切反色底"))
                .child(crate::ui::widgets::checkerboard_toggle_icon(
                    15.,
                    crate::palette::checkerboard_toggle_ring(true),
                ))
                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                    this.set_hover_target(toggle_key, if *h { 1. } else { 0. });
                    if *h {
                        this.tip_enter("preview", toggle_key);
                    } else {
                        this.tip_leave("preview", toggle_key);
                    }
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _, cx| {
                        this.tip_press("preview", toggle_key);
                        cx.stop_propagation();
                    }),
                )
                .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, _, cx| {
                    if ev.is_held {
                        return;
                    }
                    if matches!(ev.keystroke.key.as_str(), "enter" | "return" | "space") {
                        cx.stop_propagation();
                        this.toggle_overlay_checkerboard();
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.toggle_overlay_checkerboard();
                    cx.notify();
                }));
            let toggle_btn = with_icon_tip(
                toggle_btn,
                &p,
                self.active_tip(),
                toggle_key,
                crate::ui::tooltip::TipPlacement::AboveLeft,
                crate::i18n::t("切反色底"),
                None,
            );
            ctrl = ctrl
                .child(div().w(px(1.)).h(px(15.)).bg(capsule_sep))
                .child(toggle_btn);
        }
        ctrl
    }
}
