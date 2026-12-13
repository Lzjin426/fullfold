//! Quiet gallery cards.

use super::*;

impl AppView {
    pub(super) fn quiet_card(
        &mut self,
        image: &QuietImage,
        first: bool,
        flat_ix: usize,
        card_w: f32,
        card_h: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let key = format!("qg:{}", image.rel);
        let hover = self.hover_value(&key);
        let root = self
            .quiet.root
            .clone()
            .unwrap_or_else(|| PathBuf::from("."));
        let abs = image.abs_path(&root);
        let thumb = self
            .quiet.thumbs
            .thumb(image, flat_ix, &root, &self.bg, 512);
        let has_thumb = thumb.is_some();
        let failed = self.quiet.thumbs.failed(&(abs.clone(), 512));
        let name = image.name.clone();
        let abs_for_menu = abs.clone();
        let name_for_menu = name.clone();
        let image_for_preview = image.clone();

        let mut card = div()
            .id(key.clone())
            .relative()
            .w(px(card_w))
            .h(px(card_h))
            .flex_shrink_0()
            .rounded(px(crate::palette::RADIUS_CARD))
            .border_1()
            .border_color(p.card_border)
            .overflow_hidden()
            .cursor_pointer()
            // 缩略图未就绪：与图库一致的静态骨架底色占位，就绪后原位淡入替换。
            .when(!has_thumb, |d| d.bg(skeleton::skeleton_base(&p)))
            .children(thumb.map(|path| {
                img(path.as_path())
                    .absolute()
                    .inset_0()
                    .size_full()
                    .rounded(px(inner_border_radius(crate::palette::RADIUS_CARD, 1.0)))
                    .object_fit(ObjectFit::Cover)
                    .image_cache(&self.library.image_cache)
                    .with_animation(
                        ElementId::Name(format!("qg-fade:{}", image.rel).into()),
                        Animation::new(std::time::Duration::from_millis(160))
                            .with_easing(ease_out_quint()),
                        |el, delta| el.opacity(delta),
                    )
            }))
            .when(!has_thumb && failed, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon_el(IconName::ImageOff, 18., p.text_tertiary)),
                )
            })
            .when(hover > 0.02, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(px(40.))
                        .px(px(9.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .bg(hsla(0., 0., 0., 0.62 * hover.min(1.0)))
                        .rounded_b(px(inner_border_radius(
                            crate::palette::RADIUS_CARD,
                            1.0,
                        )))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(metrics::TEXT_BADGE))
                                .text_color(hsla(0., 0., 1., 0.92))
                                .child(name.clone()),
                        )
                        .child(
                            div()
                                .id(format!("qg:import:{0}", image.rel))
                                .flex_shrink_0()
                                .h(px(22.))
                                .px(px(7.))
                                .rounded(px(6.))
                                .bg(hsla(0., 0., 1., 0.92))
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .cursor_pointer()
                                .child(icon_el(IconName::Download, 11., hsla(0., 0., 0.1, 1.)))
                                .child(
                                    div()
                                        .text_size(px(metrics::TEXT_BADGE))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(hsla(0., 0., 0.1, 1.))
                                        .child("导入"),
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener({
                                        let abs = abs_for_menu.clone();
                                        let name = name_for_menu.clone();
                                        move |this, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            this.open_quiet_import_menu(
                                                abs.clone(),
                                                name.clone(),
                                                ev.position,
                                                cx,
                                            );
                                        }
                                    }),
                                ),
                        ),
                )
            })
            .on_hover(cx.listener({
                let key = key.clone();
                move |this, h: &bool, _, cx| {
                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    if ev.click_count >= 2 {
                        return;
                    }
                    this.open_quiet_image_preview(&image_for_preview);
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_quiet_import_menu(
                        abs_for_menu.clone(),
                        name_for_menu.clone(),
                        ev.position,
                        cx,
                    );
                }),
            );
        #[cfg(feature = "devtools")]
        {
            if first {
                card = card.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.quiet_card_first.clone(),
                ));
            }
        }
        card
    }

    /// 列表模式单行：48px 高，缩略图 + 名称 + 相对路径 + 文件大小（与图库列表同高）。
    pub(super) fn render_quiet_list_row(
        &mut self,
        first: bool,
        flat_ix: usize,
        image: QuietImage,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let key = format!("qg:{}", image.rel);
        let hover = self.hover_value(&key);
        let root = self
            .quiet.root
            .clone()
            .unwrap_or_else(|| PathBuf::from("."));
        let abs = image.abs_path(&root);
        let thumb = self
            .quiet.thumbs
            .thumb(&image, flat_ix, &root, &self.bg, 256);
        let has_thumb = thumb.is_some();
        let failed = self.quiet.thumbs.failed(&(abs.clone(), 256));
        let name = image.name.clone();
        let rel = image.rel.clone();
        let size_text = crate::fake::fmt_size(image.size);
        let abs_for_menu = abs.clone();
        let name_for_menu = name.clone();
        let image_for_preview = image.clone();
        let mut row = h_flex()
            .id(key.clone())
            .h(px(QUIET_LIST_ROW_H))
            .px(px(10.))
            .gap(px(10.))
            .items_center()
            .rounded(px(crate::palette::RADIUS_CONTROL))
            .cursor_pointer()
            .bg(alpha_mul(p.hover, hover))
            .child(
                div()
                    .relative()
                    .w(px(32.))
                    .h(px(32.))
                    .flex_shrink_0()
                    .rounded(px(6.))
                    .overflow_hidden()
                    .when(!has_thumb, |d| d.bg(skeleton::skeleton_base(&p)))
                    .children(thumb.map(|path| {
                        img(path.as_path())
                            .absolute()
                            .inset_0()
                            .size_full()
                            .rounded(px(5.))
                            .object_fit(ObjectFit::Cover)
                            .image_cache(&self.library.image_cache)
                            .with_animation(
                                ElementId::Name(format!("qg-fade:{}", image.rel).into()),
                                Animation::new(std::time::Duration::from_millis(160))
                                    .with_easing(ease_out_quint()),
                                |el, delta| el.opacity(delta),
                            )
                    }))
                    .when(!has_thumb && failed, |d| {
                        d.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon_el(IconName::ImageOff, 14., p.text_tertiary)),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(metrics::TEXT_BODY))
                    .text_color(p.text)
                    .child(name),
            )
            .child(
                div()
                    .max_w(px(320.))
                    .min_w(px(0.))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .text_color(p.text_tertiary)
                    .child(rel),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(metrics::TEXT_CAPTION))
                    .text_color(p.text_tertiary)
                    .child(size_text),
            )
            .on_hover(cx.listener({
                let key = key.clone();
                move |this, h: &bool, _, cx| {
                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    if ev.click_count >= 2 {
                        return;
                    }
                    this.open_quiet_image_preview(&image_for_preview);
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_quiet_import_menu(
                        abs_for_menu.clone(),
                        name_for_menu.clone(),
                        ev.position,
                        cx,
                    );
                }),
            );
        #[cfg(feature = "devtools")]
        {
            if first {
                row = row.child(crate::devtools::rect_probe(
                    self.devtools_hub.rects.quiet_card_first.clone(),
                ));
            }
        }
        row
    }

    /// 右键 / 悬停「导入」共用：弹出目标文件夹菜单（默认收件箱）。
    pub(super) fn open_quiet_import_menu(
        &mut self,
        abs: PathBuf,
        name: String,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.navigation.context_menu = Some(ContextMenu {
            kind: ContextMenuKind::QuietImage { abs, name },
            pos,
        });
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }
}
