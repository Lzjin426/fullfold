//! Quiet gallery cards.

use super::*;
use crate::ui::compare_window::DragOutPayload;
use crate::{
    ContextMenu, ContextMenuKind, DragQuietImages, DragThumbGhost, QuietDragItem,
};

/// 悬停导入操作条是离散交互层：只看当前真实悬停卡片，不随 hover 淡出浮点延迟残留。
pub(crate) fn quiet_card_actions_visible(hovered: bool, selected: bool) -> bool {
    hovered && !selected
}

#[cfg(test)]
pub(crate) fn quiet_video_duration_label_for_test(duration_ms: u64) -> String {
    quiet_video_duration_label(duration_ms)
}

/// 外部仓库视频卡片的时长角标文案：未知时长显示「视频」兜底。
pub(crate) fn quiet_video_duration_label(duration_ms: u64) -> String {
    fullfold_core::quiet_gallery::format_duration_ms(duration_ms)
        .unwrap_or_else(|| crate::i18n::t("视频").to_string())
}

impl AppView {
    /// 外部仓库卡片/行拖拽载荷：多选整组或单张图片；每项按自身来源根解析绝对路径。
    fn quiet_drag_payload(
        &self,
        key: &str,
        root: &Path,
        image: &QuietImage,
        abs: &Path,
    ) -> DragQuietImages {
        let multi = self.quiet.selection.len() > 1
            && self.quiet.selection.iter().any(|selected| selected == key);
        if multi {
            let items = self
                .quiet
                .flat
                .iter()
                .enumerate()
                .filter(|(ix, _)| self.quiet.item_key(*ix).is_some_and(|k| self.quiet.selection.contains(&k)))
                .map(|(ix, img)| QuietDragItem {
                    abs: img.abs_path(&self.quiet.item_root(ix).unwrap_or_else(|| root.to_path_buf())),
                    name: img.name.clone(),
                    width: img.width,
                    height: img.height,
                    is_video: img.is_video,
                })
                .collect();
            DragQuietImages { items }
        } else {
            DragQuietImages {
                items: vec![QuietDragItem {
                    abs: abs.to_path_buf(),
                    name: image.name.clone(),
                    width: image.width,
                    height: image.height,
                    is_video: image.is_video,
                }],
            }
        }
    }

    pub(super) fn quiet_card(
        &mut self,
        image: &QuietImage,
        flat_ix: usize,
        card_w: f32,
        card_h: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let item_key = self
            .quiet
            .item_key(flat_ix)
            .unwrap_or_else(|| image.rel.clone());
        let key = format!("qg:{item_key}");
        let hover = self.hover_value(&key);
        let selected = self.quiet.selection.iter().any(|selected| selected == &item_key);
        let show_actions =
            quiet_card_actions_visible(self.quiet.hovered == Some(flat_ix), selected);
        let root = self
            .quiet
            .item_root(flat_ix)
            .or_else(|| self.quiet.root.clone())
            .unwrap_or_else(|| PathBuf::from("."));
        let abs = image.abs_path(&root);
        let thumb_key = image.thumb_source(&root);
        let is_apple = image.is_apple_photo();
        let is_video = image.is_video;
        let cloud = self.quiet.thumbs.cloud(&(thumb_key.clone(), 512));
        let eagle = self.quiet_image_is_eagle(flat_ix);
        let thumb = if cloud {
            None
        } else {
            self.quiet
                .thumbs
                .thumb(image, flat_ix, &root, &self.bg, 512, eagle)
        };
        if let Some(path) = &thumb {
            self.note_quiet_thumb_path(path);
        }
        let has_thumb = thumb.is_some();
        let failed = self.quiet.thumbs.failed(&(thumb_key.clone(), 512));
        let apple_image = is_apple && !is_video;
        let apple_action = self.apple_card_local_action(
            image,
            &thumb_key,
            512,
            has_thumb,
            cloud,
            failed,
        );
        let apple_placeholder_el = (!matches!(
            apple_action,
            super::apple_placeholder::AppleLocalAction::None
        ))
        .then(|| {
            self.apple_placeholder(
                apple_action,
                image.source_id.clone(),
                format!("qg:apple-card:{}", image.rel),
                false,
                selected,
                &thumb_key,
                p,
                cx,
            )
        });
        let name = image.name.clone();
        let abs_for_menu = abs.clone();
        let name_for_menu = name.clone();
        let apple_local_id = image.source_id.clone();
        let duration_label = quiet_video_duration_label(image.duration_ms);
        let drag_payload = self.quiet_drag_payload(&item_key, &root, image, &abs);
        let drag_owner = cx.weak_entity();
        let drag_thumb_source = thumb_key.clone();
        let ghost_thumb = thumb.clone();
        let ghost_cache = self.library.image_cache.clone();
        let ghost_bg = skeleton::skeleton_base(&p);
        let ghost_border = p.card_border;
        let ghost_badge = p.badge;
        let flat_ix_copy = flat_ix;
        let rel = item_key.clone();
        let radius = crate::palette::RADIUS_CARD;
        let media_radius = if selected {
            8.0
        } else {
            inner_border_radius(radius, 1.0)
        };
        let visual = {
            let cache = self.library.image_cache.read(cx);
            crate::state::presentation::quiet_card_fade_plan(
                &mut self.presentation.quiet_card_fade,
                &rel, thumb.as_deref(), &cache, crate::Instant::now(),
            )
        };
        let ready = visual.ready_image.is_some();
        let thumb_layer = crate::ui::thumb_layers::quiet_thumb(
            thumb.as_deref(),
            visual.ready_image,
            &self.library.image_cache,
            media_radius,
            if is_apple && self.quiet.apple.layout_mode != AppleLayoutMode::Square {
                ObjectFit::Contain
            } else {
                ObjectFit::Cover
            },
            &rel,
            visual.animate_fade,
        );

        let inner = div()
            .relative()
            .size_full()
            .rounded(px(if selected { 8.0 } else { radius }))
            .when(!ready, |d| d.bg(skeleton::skeleton_base(&p)))
            .when(ready && crate::transparency::thumb_shows_transparent_surface(thumb.as_deref()), |d| d.bg(crate::palette::thumb_grid_surface(p.is_dark)))
            .when(!selected, |d| d.border_1().border_color(if crate::transparency::thumb_shows_transparent_surface(thumb.as_deref()) { crate::palette::thumb_grid_border(p.is_dark) } else { p.card_border }))
            .overflow_hidden()
            .child(crate::ui::shared::tile_rects::tile_rect_probe(&self.navigation.tile_rects, format!("q:{}", image.rel)))
            .children(thumb_layer)
            .children(apple_placeholder_el)
            .when(crate::state::apple_live::shows_card_live_badge(image, selected), |d| {
                d.child(crate::ui::widgets::animated_corner_badge(8., 8.))
            })
            .when(!has_thumb && cloud && !apple_image, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(3.))
                        .child(icon_el(IconName::Cloud, 22., p.text_secondary))
                        .child(
                            div()
                                .text_size(px(10.))
                                .text_color(p.text_tertiary)
                                .child(crate::i18n::t("iCloud 云端")),
                        ),
                )
            })
            .when(!has_thumb && failed && !cloud && !apple_image, |d| {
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
            .when(is_video, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(8.))
                        .right(px(8.))
                        .h(px(20.))
                        .px(px(6.))
                        .rounded(px(6.))
                        .bg(hsla(0., 0., 0., 0.68))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(icon_el(IconName::Play, 10., hsla(0., 0., 1., 0.96)))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(hsla(0., 0., 1., 0.96))
                                .child(duration_label.clone()),
                        ),
                )
            })
            .when(selected, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(8.))
                        .left(px(8.))
                        .w(px(20.))
                        .h(px(20.))
                        .rounded(px(10.))
                        .bg(p.accent)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon_el(IconName::Check, metrics::ICON_INLINE, white())),
                )
            })
            .when(show_actions, |d| {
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
                        .rounded_b(px(media_radius))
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
                                .id(format!("qg:import:{rel}"))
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
                                        .child(crate::i18n::t("导入")),
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener({
                                        let abs = abs_for_menu.clone();
                                        let name = name_for_menu.clone();
                                        let apple_id = apple_local_id.clone();
                                        move |this, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            if is_apple {
                                                this.open_apple_import_menu(
                                                    apple_id.clone(),
                                                    name.clone(),
                                                    is_video,
                                                    ev.position,
                                                    cx,
                                                );
                                            } else {
                                                this.open_quiet_import_menu(
                                                    abs.clone(),
                                                    name.clone(),
                                                    ev.position,
                                                    cx,
                                                );
                                            }
                                        }
                                    }),
                                ),
                        ),
                )
            });

        let mut card = div()
            .id(key.clone())
            .relative()
            .w(px(card_w))
            .h(px(card_h))
            .flex_shrink_0()
            .rounded(px(radius))
            .cursor_pointer()
            .when(selected, |d| {
                d.bg(p.canvas)
                    .p(px(2.5))
                    .border_2()
                    .border_color(p.accent)
            })
            .child(inner)
            .on_drag(drag_payload, move |d, offset, window, cx| {
                let (w, h, pad_x, pad_y) = crate::drag_ghost_geometry(card_w, card_h);
                DragThumbGhost {
                    w,
                    h,
                    pad_x,
                    pad_y,
                    radius: crate::DRAG_GHOST_RADIUS,
                    thumb: ghost_thumb.clone(),
                    bg: ghost_bg,
                    border: ghost_border,
                    badge: ghost_badge,
                    count: d.items.len(),
                    image_cache: ghost_cache.clone(),
                    native_preview: false,
                }
                .start(
                    (d.items.len() == 1 && !d.items[0].is_video)
                        .then(|| DragOutPayload::Quiet(d.items.clone())),
                    Some(&drag_thumb_source),
                    offset,
                    &drag_owner,
                    window,
                    cx,
                )
            })
            .on_hover(cx.listener({
                let key = key.clone();
                move |this, h: &bool, _, cx| {
                    if *h {
                        this.quiet.hovered = Some(flat_ix_copy);
                    } else if this.quiet.hovered == Some(flat_ix_copy) {
                        this.quiet.hovered = None;
                    }
                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.on_quiet_card_click(flat_ix_copy, ev, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if !this
                        .quiet
                        .selection
                        .iter()
                        .any(|selected| selected == &rel)
                    {
                        this.quiet.selection = vec![rel.clone()];
                        this.quiet.anchor_rel = Some(rel.clone());
                    }
                    if is_apple {
                        this.open_apple_import_menu(
                            apple_local_id.clone(),
                            name_for_menu.clone(),
                            is_video,
                            ev.position,
                            cx,
                        );
                    } else {
                        this.open_quiet_import_menu(
                            abs_for_menu.clone(),
                            name_for_menu.clone(),
                            ev.position,
                            cx,
                        );
                    }
                }),
            );
        #[cfg(feature = "devtools")]
        if flat_ix == 0 {
            card = card.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_card_first.clone(),
            ));
        }
        card
    }

    /// 列表模式单行：48px 高，缩略图 + 名称 + 相对路径 + 文件大小（与图库列表同高）。
    pub(super) fn render_quiet_list_row(
        &mut self,
        flat_ix: usize,
        image: QuietImage,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = self.palette;
        let item_key = self
            .quiet
            .item_key(flat_ix)
            .unwrap_or_else(|| image.rel.clone());
        let key = format!("qg:{item_key}");
        let hover = self.hover_value(&key);
        let selected = self.quiet.selection.iter().any(|selected| selected == &item_key);
        let root = self
            .quiet
            .item_root(flat_ix)
            .or_else(|| self.quiet.root.clone())
            .unwrap_or_else(|| PathBuf::from("."));
        let abs = image.abs_path(&root);
        let thumb_key = image.thumb_source(&root);
        let is_apple = image.is_apple_photo();
        let is_video = image.is_video;
        let cloud = self.quiet.thumbs.cloud(&(thumb_key.clone(), 256));
        let eagle = self.quiet_image_is_eagle(flat_ix);
        let thumb = if cloud {
            None
        } else {
            self.quiet
                .thumbs
                .thumb(&image, flat_ix, &root, &self.bg, 256, eagle)
        };
        if let Some(path) = &thumb {
            self.note_quiet_thumb_path(path);
        }
        let has_thumb = thumb.is_some();
        let failed = self.quiet.thumbs.failed(&(thumb_key.clone(), 256));
        let apple_image = is_apple && !is_video;
        let apple_action = self.apple_card_local_action(
            &image,
            &thumb_key,
            256,
            has_thumb,
            cloud,
            failed,
        );
        let apple_placeholder_el = (!matches!(
            apple_action,
            super::apple_placeholder::AppleLocalAction::None
        ))
        .then(|| {
            self.apple_placeholder(
                apple_action,
                image.source_id.clone(),
                format!("qg:apple-row:{}", image.rel),
                true,
                false,
                &thumb_key,
                p,
                cx,
            )
        });
        let name = image.name.clone();
        let rel = item_key.clone();
        let apple_local_id = image.source_id.clone();
        let dims = if is_video {
            quiet_video_duration_label(image.duration_ms)
        } else if image.width > 0 && image.height > 0 {
            format!("{} × {}", image.width, image.height)
        } else {
            crate::i18n::t("尺寸未知").to_string()
        };
        let size_text = crate::fake::fmt_size(image.size);
        let abs_for_menu = abs.clone();
        let name_for_menu = name.clone();
        let drag_payload = self.quiet_drag_payload(&item_key, &root, &image, &abs);
        let drag_owner = cx.weak_entity();
        let drag_thumb_source = thumb_key.clone();
        let ghost_thumb = thumb.clone();
        let ghost_cache = self.library.image_cache.clone();
        let ghost_bg = skeleton::skeleton_base(&p);
        let ghost_border = p.card_border;
        let ghost_badge = p.badge;
        let bg = if selected {
            p.accent_soft
        } else if hover > 0.001 {
            crate::palette::alpha_mul(p.hover, hover)
        } else {
            crate::palette::transparent()
        };
        let list_w = self.collection.content_w;
        let show_rel = list_w >= 680.0;
        let show_date = list_w >= 520.0;
        let visual = {
            let cache = self.library.image_cache.read(cx);
            crate::state::presentation::quiet_card_fade_plan(
                &mut self.presentation.quiet_card_fade,
                &rel, thumb.as_deref(), &cache, crate::Instant::now(),
            )
        };
        let ready = visual.ready_image.is_some();
        let thumb_layer = crate::ui::thumb_layers::quiet_thumb(
            thumb.as_deref(),
            visual.ready_image,
            &self.library.image_cache,
            5.0,
            ObjectFit::Cover,
            &rel,
            visual.animate_fade,
        );
        let mut row = h_flex()
            .id(key.clone())
            .relative()
            .w_full()
            .h(px(QUIET_LIST_ROW_H))
            .px(px(10.))
            .gap(px(10.))
            .items_center()
            .rounded(px(crate::palette::RADIUS_CONTROL))
            .cursor_pointer()
            .bg(bg)
            .child(
                div()
                    .relative()
                    .w(px(32.))
                    .h(px(32.))
                    .flex_shrink_0()
                    .rounded(px(6.))
                    .overflow_hidden()
                    .child(crate::ui::shared::tile_rects::tile_rect_probe(
                        &self.navigation.tile_rects,
                        format!("q:{}", image.rel),
                    ))
                    .when(!ready, |d| d.bg(skeleton::skeleton_base(&p)))
                    .when(ready && crate::transparency::thumb_shows_transparent_surface(thumb.as_deref()), |d| crate::ui::widgets::transparent_card_surface(d, p.is_dark))
                    .children(thumb_layer)
                    .children(apple_placeholder_el)
                    .when(!has_thumb && cloud && !apple_image, |d| {
                        d.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon_el(IconName::Cloud, 15., p.text_secondary)),
                        )
                    })
                    .when(!has_thumb && failed && !cloud && !apple_image, |d| {
                        d.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon_el(IconName::ImageOff, 14., p.text_tertiary)),
                        )
                    })
                    .when(is_video, |d| {
                        d.child(
                            div()
                                .absolute()
                                .right(px(2.))
                                .bottom(px(2.))
                                .w(px(15.))
                                .h(px(15.))
                                .rounded(px(4.))
                                .bg(hsla(0., 0., 0., 0.68))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon_el(IconName::Play, 9., hsla(0., 0., 1., 0.96))),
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
                    .when(selected, |d| d.font_weight(FontWeight::MEDIUM))
                    .text_color(p.text)
                    .child(name),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(104.))
                    .text_right()
                    .whitespace_nowrap()
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child(dims),
            )
            .when(show_rel, |d| {
                d.child(
                    div()
                        .max_w(px(220.))
                        .min_w(px(0.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_size(px(metrics::TEXT_CAPTION))
                        .text_color(p.text_tertiary)
                        .child(rel.clone()),
                )
            })
            .child(
                div()
                    .flex_shrink_0()
                    .w(px(76.))
                    .text_right()
                    .whitespace_nowrap()
                    .text_size(px(12.))
                    .text_color(p.text_tertiary)
                    .child(size_text),
            )
            .when(show_date, |d| {
                d.child(
                    div()
                        .flex_shrink_0()
                        .w(px(86.))
                        .text_right()
                        .whitespace_nowrap()
                        .text_size(px(12.))
                        .text_color(p.text_tertiary)
                        .child(
                            super::apple_timeline::utc_ymd_from_ms(image.mtime)
                                .map(|(y, m, d)| format!("{y:04}-{m:02}-{d:02}"))
                                .unwrap_or_else(|| "—".to_string()),
                        ),
                )
            })
            .on_drag(drag_payload, move |d, offset, window, cx| {
                let (w, h, pad_x, pad_y) = crate::drag_ghost_geometry(34., 34.);
                DragThumbGhost {
                    w,
                    h,
                    pad_x,
                    pad_y,
                    radius: crate::DRAG_GHOST_RADIUS,
                    thumb: ghost_thumb.clone(),
                    bg: ghost_bg,
                    border: ghost_border,
                    badge: ghost_badge,
                    count: d.items.len(),
                    image_cache: ghost_cache.clone(),
                    native_preview: false,
                }
                .start(
                    (d.items.len() == 1 && !d.items[0].is_video)
                        .then(|| DragOutPayload::Quiet(d.items.clone())),
                    Some(&drag_thumb_source),
                    offset,
                    &drag_owner,
                    window,
                    cx,
                )
            })
            .on_hover(cx.listener({
                let key = key.clone();
                move |this, h: &bool, _, cx| {
                    if *h {
                        this.quiet.hovered = Some(flat_ix);
                    } else if this.quiet.hovered == Some(flat_ix) {
                        this.quiet.hovered = None;
                    }
                    this.set_hover_target(&key, if *h { 1. } else { 0. });
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.on_quiet_card_click(flat_ix, ev, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if !this
                        .quiet
                        .selection
                        .iter()
                        .any(|selected| selected == &rel)
                    {
                        this.quiet.selection = vec![rel.clone()];
                        this.quiet.anchor_rel = Some(rel.clone());
                    }
                    if is_apple {
                        this.open_apple_import_menu(
                            apple_local_id.clone(),
                            name_for_menu.clone(),
                            is_video,
                            ev.position,
                            cx,
                        );
                    } else {
                        this.open_quiet_import_menu(
                            abs_for_menu.clone(),
                            name_for_menu.clone(),
                            ev.position,
                            cx,
                        );
                    }
                }),
            );
        #[cfg(feature = "devtools")]
        if flat_ix == 0 {
            row = row.child(crate::devtools::rect_probe(
                self.devtools_hub.rects.quiet_card_first.clone(),
            ));
        }
        row
    }

    /// 右键 / 悬停「导入」共用：弹出目标文件夹菜单（默认收件箱）。
    pub(crate) fn open_quiet_import_menu(
        &mut self,
        abs: PathBuf,
        name: String,
        pos: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        self.show_context_menu(ContextMenu {
            kind: ContextMenuKind::QuietImage { abs, name },
            pos,
        });
        #[cfg(feature = "devtools")]
        {
            self.dev_dirty = true;
        }
        cx.notify();
    }

    /// 批量的「导入所选 N 张」：同一套文件夹菜单，落选时走一次批量导入任务。
    pub(crate) fn open_quiet_batch_menu(&mut self, pos: Point<Pixels>, cx: &mut Context<Self>) {
        let keys = self.quiet.selection.clone();
        if keys.is_empty() {
            return;
        }
        self.show_context_menu(ContextMenu {
            kind: ContextMenuKind::QuietBatch { keys },
            pos,
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::quiet_card_actions_visible;

    #[test]
    fn quiet_card_actions_follow_real_hover_only() {
        assert!(quiet_card_actions_visible(true, false));
        assert!(!quiet_card_actions_visible(false, false));
        assert!(!quiet_card_actions_visible(true, true));
    }
}
