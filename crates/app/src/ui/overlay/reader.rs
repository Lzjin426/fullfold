//! Overlay reader.

use super::*;

impl AppView {
    pub fn render_reader(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let now = Instant::now();
        let (prog, closing) = {
            let rd = self.reader.as_ref()?;
            (rd.anim.value(now).clamp(0.0, 1.0), rd.closing)
        };
        let frame = overlay_frame(prog);
        let p = self.palette;
        let (title, markdown, error, source_line) = {
            let rd = self.reader.as_ref()?;
            (
                rd.title.clone(),
                rd.markdown.clone(),
                rd.error.clone(),
                self.reader_source_line(),
            )
        };
        let dir = self.reader.as_ref().and_then(|rd| rd.dir.clone());
        let source_url = self.reader.as_ref().and_then(|rd| rd.source_url.clone());
        let _ = closing;

        let panel_w = (self.viewport_w - 160.0).clamp(420.0, 880.0);
        let panel_h = (self.viewport_h - 120.0).max(360.0);
        let content_w = (panel_w - 72.0).max(240.0);
        let resolver = crate::reader_images::ReaderImageResolver::new(
            dir.clone(),
            std::collections::HashMap::new(),
        );
        let click_resolver = resolver.clone();
        let weak = cx.weak_entity();
        let on_click: crate::reader_images::ImageClickFn =
            std::sync::Arc::new(move |dest: &str, _window: &mut Window, cx: &mut App| {
                let ext = std::path::Path::new(dest)
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("");
                let Some(path) = crate::reader_images::clickable_image_path(&click_resolver, dest)
                else {
                    return;
                };
                if !path.to_string_lossy().contains("://")
                    && crate::media_sniff::is_animated_image_file(&path, ext)
                {
                    return;
                }
                let _ = weak.update(cx, |app, cx| {
                    app.open_overlay_reader_image_preview(path, cx)
                });
            });
        let extensions = crate::math::extensions().plugin(
            crate::ui::reader_pane::CenteredImagePlugin::new(
                std::collections::HashMap::new(),
                content_w,
                resolver,
                source_url,
                Some(on_click),
            ),
        );

        let body: AnyElement = if let Some(text) = markdown {
            let image_dir = dir.clone();
            div()
                .flex_1()
                .min_h(px(0.))
                .overflow_y_scrollbar()
                .px(px(36.))
                .pt(px(18.))
                .pb(px(28.))
                .child(
                    TextView::markdown(
                        SharedString::from(format!("rd-md-{title}")),
                        SharedString::from(text),
                    )
                    .selectable(true)
                    .markdown_extensions(extensions)
                    .image_source(move |uri: &SharedUri| {
                        let dest = uri.to_string();
                        if dest.contains("://") {
                            return ImageSource::from(dest);
                        }
                        match &image_dir {
                            Some(dir) => ImageSource::from(dir.join(dest)),
                            None => ImageSource::from(dest),
                        }
                    }),
                )
                .into_any_element()
        } else if let Some(err) = error {
            div()
                .flex_1()
                .px(px(36.))
                .pt(px(24.))
                .text_size(px(13.))
                .text_color(p.danger)
                .child(crate::i18n::tf("正文加载失败：{err}", &[("err", format!("{}", err))]))
                .into_any_element()
        } else {
            div()
                .flex_1()
                .px(px(36.))
                .pt(px(24.))
                .text_size(px(13.))
                .text_color(p.text_tertiary)
                .child(crate::i18n::t("正在载入正文…"))
                .into_any_element()
        };

        let btn_hover_copy = self.hover_value("rd:copy");
        let btn_hover_export = self.hover_value("rd:export");

        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        // 点背景关闭（面板自身会 stop_propagation）
                        let _ = ev;
                        this.close_reader();
                        cx.notify();
                    }),
                )
                .child(
                    crate::ui::shared::modal_shell::backdrop(hsla(0., 0., 0.04, 0.92 * frame.alpha)),
                )
                .child(
                    v_flex()
                        .relative()
                        .size_full()
                        .items_center()
                        .justify_center()
                        .opacity(frame.alpha)
                        .pt(px(frame.translate_y))
                        .child(
                            v_flex()
                                .relative()
                                .w(px(panel_w))
                                .h(px(panel_h))
                                .rounded(px(crate::palette::RADIUS_DIALOG))
                                .bg(p.raised)
                                .border_1()
                                .border_color(p.card_border)
                                .overflow_hidden()
                                .shadow(vec![BoxShadow {
                                    color: hsla(0., 0., 0., 0.35),
                                    offset: point(px(0.), px(18.)),
                                    blur_radius: px(48.),
                                    spread_radius: px(0.),
                                    inset: false,
                                }])
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .child(
                                    h_flex()
                                        .h(px(56.))
                                        .px(px(16.))
                                        .gap(px(10.))
                                        .items_center()
                                        .border_b_1()
                                        .border_color(p.divider)
                                        .child(
                                            self.overlay_icon_button_tinted(
                                                "rd:close",
                                                IconName::X,
                                                p.text_secondary,
                                                cx,
                                            )
                                            .on_click(cx.listener(
                                                |this, _: &ClickEvent, _, cx| {
                                                    this.close_reader();
                                                    cx.notify();
                                                },
                                            )),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w(px(0.))
                                                .gap(px(1.))
                                                .child(
                                                    div()
                                                        .text_size(px(14.))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(p.text)
                                                        .text_ellipsis()
                                                        .child(title),
                                                )
                                                .when(!source_line.is_empty(), |d| {
                                                    d.child(
                                                        div()
                                                            .text_size(px(11.5))
                                                            .text_color(p.text_tertiary)
                                                            .text_ellipsis()
                                                            .child(source_line),
                                                    )
                                                }),
                                        )
                                        .child(
                                            div()
                                                .id("rd:copy")
                                                .h(px(30.))
                                                .px(px(12.))
                                                .rounded(px(15.))
                                                .bg(alpha_mul(p.hover, 0.4 + 0.6 * btn_hover_copy))
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .cursor_pointer()
                                                .on_click(cx.listener(
                                                    |this, _: &ClickEvent, _, cx| {
                                                        this.reader_copy(cx);
                                                    },
                                                ))
                                                .on_hover(cx.listener(
                                                    |this, h: &bool, _, cx| {
                                                        this.set_hover_target(
                                                            "rd:copy",
                                                            if *h { 1. } else { 0. },
                                                        );
                                                        cx.notify();
                                                    },
                                                ))
                                                .child(icon_el(IconName::Copy, 13., p.text_secondary))
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .text_color(p.text_secondary)
                                                        .child(crate::i18n::t("复制")),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .id("rd:export")
                                                .h(px(30.))
                                                .px(px(12.))
                                                .rounded(px(15.))
                                                .bg(alpha_mul(
                                                    p.hover,
                                                    0.4 + 0.6 * btn_hover_export,
                                                ))
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .cursor_pointer()
                                                .on_click(cx.listener(
                                                    |this, _: &ClickEvent, window, cx| {
                                                        this.reader_export_quiet(window, cx);
                                                    },
                                                ))
                                                .on_hover(cx.listener(
                                                    |this, h: &bool, _, cx| {
                                                        this.set_hover_target(
                                                            "rd:export",
                                                            if *h { 1. } else { 0. },
                                                        );
                                                        cx.notify();
                                                    },
                                                ))
                                                .child(icon_el(
                                                    IconName::Download,
                                                    13.,
                                                    p.text_secondary,
                                                ))
                                                .child(
                                                    div()
                                                        .text_size(px(12.))
                                                        .text_color(p.text_secondary)
                                                        .child(crate::i18n::t("导出到 Quiet")),
                                                ),
                                        ),
                                )
                                .child(body),
                        ),
                ),
        )
    }

    // ---------- 统一右键上下文菜单 ----------
}
